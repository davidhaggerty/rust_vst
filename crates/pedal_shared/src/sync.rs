//! Tempo-synced time and rate controls.
//!
//! Every pedal with a time-based control — a delay time, an LFO rate, a stutter
//! length — gets the same three controls here: a **Sync** toggle, a **note
//! value** to lock that control to, and a **manual BPM** for hosts that do not
//! report a tempo. The host's tempo always wins when it is available, so a
//! project at 96 BPM drives the pedal automatically and a standalone host falls
//! back to the knob.
//!
//! [`SyncParams`] owns those parameters, so a pedal adopts the whole feature by
//! adding one field to its `Params` struct and calling [`SyncParams::rate_hz`]
//! or [`SyncParams::time_ms`] where it currently reads its free-running knob.
//! Sync defaults to **off**: a pedal sounds exactly as it did until the player
//! engages it.
//!
//! ```
//! # use pedal_shared::sync::{SyncParams, Subdivision};
//! # fn example(sync: &SyncParams, knob_hz: f32, host_tempo: Option<f32>) {
//! let rate_hz = sync.rate_hz(knob_hz, host_tempo);
//! # let _ = rate_hz;
//! # }
//! ```

use crate::editor::egui;
use nice_plug::prelude::{BoolParam, Enum, EnumParam, FloatParam, FloatRange, ParamSetter, Params};

use crate::ui;

/// Fallback tempo when the host does not report one, in BPM.
pub const DEFAULT_BPM: f32 = 120.0;
/// Slowest tempo the manual knob allows, in BPM.
pub const MIN_BPM: f32 = 20.0;
/// Fastest tempo the manual knob allows, in BPM.
pub const MAX_BPM: f32 = 300.0;

/// A note value a time-based control can be locked to.
///
/// The enum order is frozen: hosts store the variant index in automation
/// lanes, so new values are appended rather than inserted.
#[derive(Enum, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Subdivision {
    #[id = "1/1"]
    Whole,
    #[id = "1/2"]
    Half,
    #[id = "1/4D"]
    QuarterDotted,
    #[id = "1/4"]
    Quarter,
    #[id = "1/4T"]
    QuarterTriplet,
    #[id = "1/8D"]
    EighthDotted,
    #[id = "1/8"]
    Eighth,
    #[id = "1/8T"]
    EighthTriplet,
    #[id = "1/16"]
    Sixteenth,
    #[id = "1/16T"]
    SixteenthTriplet,
    #[id = "1/32"]
    ThirtySecond,
}

impl Subdivision {
    /// Every value, in the order the editor shows them.
    pub const ALL: [Subdivision; 11] = [
        Subdivision::Whole,
        Subdivision::Half,
        Subdivision::QuarterDotted,
        Subdivision::Quarter,
        Subdivision::QuarterTriplet,
        Subdivision::EighthDotted,
        Subdivision::Eighth,
        Subdivision::EighthTriplet,
        Subdivision::Sixteenth,
        Subdivision::SixteenthTriplet,
        Subdivision::ThirtySecond,
    ];

    /// Button text for the editor.
    pub fn label(self) -> &'static str {
        match self {
            Subdivision::Whole => "1/1",
            Subdivision::Half => "1/2",
            Subdivision::QuarterDotted => "1/4.",
            Subdivision::Quarter => "1/4",
            Subdivision::QuarterTriplet => "1/4T",
            Subdivision::EighthDotted => "1/8.",
            Subdivision::Eighth => "1/8",
            Subdivision::EighthTriplet => "1/8T",
            Subdivision::Sixteenth => "1/16",
            Subdivision::SixteenthTriplet => "1/16T",
            Subdivision::ThirtySecond => "1/32",
        }
    }

    /// How many quarter-note beats this value spans.
    pub fn beats(self) -> f32 {
        match self {
            Subdivision::Whole => 4.0,
            Subdivision::Half => 2.0,
            Subdivision::QuarterDotted => 1.5,
            Subdivision::Quarter => 1.0,
            Subdivision::QuarterTriplet => 2.0 / 3.0,
            Subdivision::EighthDotted => 0.75,
            Subdivision::Eighth => 0.5,
            Subdivision::EighthTriplet => 1.0 / 3.0,
            Subdivision::Sixteenth => 0.25,
            Subdivision::SixteenthTriplet => 1.0 / 6.0,
            Subdivision::ThirtySecond => 0.125,
        }
    }
}

/// Seconds per quarter-note beat at `bpm`. Nonsense tempos fall back to
/// [`DEFAULT_BPM`] rather than producing a NaN rate downstream.
#[inline]
pub fn seconds_per_beat(bpm: f32) -> f32 {
    let bpm = if bpm.is_finite() { bpm.clamp(1.0, 1_000.0) } else { DEFAULT_BPM };
    60.0 / bpm
}

/// How often a note value of `beats` quarter notes repeats, in Hz.
#[inline]
pub fn rate_hz_from_beats(bpm: f32, beats: f32) -> f32 {
    1.0 / (beats.max(1.0 / 64.0) * seconds_per_beat(bpm))
}

/// How long a note value of `beats` quarter notes lasts, in milliseconds.
#[inline]
pub fn ms_from_beats(bpm: f32, beats: f32) -> f32 {
    beats.max(1.0 / 64.0) * seconds_per_beat(bpm) * 1_000.0
}

/// Cycles per second of `subdiv` at `bpm` — the LFO rate for a synced modulation.
#[inline]
pub fn sync_rate_hz(bpm: f32, subdiv: Subdivision) -> f32 {
    rate_hz_from_beats(bpm, subdiv.beats())
}

/// Milliseconds one `subdiv` lasts at `bpm` — the delay time for a synced echo.
#[inline]
pub fn sync_ms(bpm: f32, subdiv: Subdivision) -> f32 {
    ms_from_beats(bpm, subdiv.beats())
}

/// The sync controls every time-based pedal shares.
///
/// Embed it with `#[nested]` so the fields become normal parameters, then read
/// [`rate_hz`](SyncParams::rate_hz) / [`time_ms`](SyncParams::time_ms) wherever
/// the pedal used to read its free-running knob.
#[derive(Params)]
pub struct SyncParams {
    /// Lock the time control to the project tempo instead of the knob.
    #[id = "sync"]
    pub sync: BoolParam,
    /// Note value the control locks to.
    #[id = "note"]
    pub note: EnumParam<Subdivision>,
    /// Tempo used when the host does not report one.
    #[id = "bpm"]
    pub bpm: FloatParam,
}

impl SyncParams {
    /// Sync controls with `subdiv` as the default note value.
    pub fn new(subdiv: Subdivision) -> Self {
        Self {
            sync: BoolParam::new("Sync", false),
            note: EnumParam::new("Note Value", subdiv),
            bpm: FloatParam::new(
                "BPM",
                DEFAULT_BPM,
                FloatRange::Linear { min: MIN_BPM, max: MAX_BPM },
            )
            .with_step_size(0.5)
            .with_unit(" BPM"),
        }
    }

    /// Whether the control is following the tempo grid.
    #[inline]
    pub fn is_synced(&self) -> bool {
        self.sync.value()
    }

    /// The tempo in force: the host's when it reports one, else the manual knob.
    pub fn tempo(&self, host_tempo: Option<f32>) -> f32 {
        match host_tempo {
            Some(tempo) if tempo.is_finite() && tempo > 0.0 => tempo.clamp(1.0, 1_000.0),
            _ => self.bpm.value().clamp(MIN_BPM, MAX_BPM),
        }
    }

    /// Resolve a modulation rate: the knob value in Hz when free, the note
    /// value when synced.
    pub fn rate_hz(&self, free_hz: f32, host_tempo: Option<f32>) -> f32 {
        if self.is_synced() {
            sync_rate_hz(self.tempo(host_tempo), self.note.value())
        } else {
            free_hz
        }
    }

    /// Resolve a delay/stutter length: the knob value in milliseconds when free,
    /// the note value when synced.
    pub fn time_ms(&self, free_ms: f32, host_tempo: Option<f32>) -> f32 {
        if self.is_synced() {
            sync_ms(self.tempo(host_tempo), self.note.value())
        } else {
            free_ms
        }
    }

    /// The synced note value in milliseconds, or `None` when the control is
    /// free — for stages that want to decide for themselves what to do with it.
    pub fn synced_time_ms(&self, host_tempo: Option<f32>) -> Option<f32> {
        self.is_synced().then(|| sync_ms(self.tempo(host_tempo), self.note.value()))
    }

    /// The synced note value as a rate in Hz, or `None` when the control is free.
    pub fn synced_rate_hz(&self, host_tempo: Option<f32>) -> Option<f32> {
        self.is_synced().then(|| sync_rate_hz(self.tempo(host_tempo), self.note.value()))
    }

    /// Short text for a status chip: `1/8 · 120 BPM`, or `Free`.
    pub fn summary(&self, host_tempo: Option<f32>) -> String {
        if self.is_synced() {
            format!("{} · {:.0} BPM", self.note.value().label(), self.tempo(host_tempo))
        } else {
            "Free".to_string()
        }
    }
}

/// A delay-time control that glides to its target instead of jumping.
///
/// A synced time changes discontinuously when the note value or the project
/// tempo moves. Feeding that straight into a delay line snaps the read pointer
/// and clicks, so every time-based stage runs its resolved milliseconds through
/// here: a 20 ms one-pole reads as a brief tape-style bend, not a glitch.
#[derive(Clone, Copy, Debug)]
pub struct TimeGlide {
    current_ms: f32,
    primed: bool,
}

impl Default for TimeGlide {
    fn default() -> Self {
        Self { current_ms: 0.0, primed: false }
    }
}

impl TimeGlide {
    /// Milliseconds to use this sample, gliding toward `target_ms`.
    pub fn next(&mut self, target_ms: f32, sample_rate: f32) -> f32 {
        if !self.primed {
            self.current_ms = target_ms;
            self.primed = true;
            return self.current_ms;
        }
        let coeff = 1.0 - (-1.0 / (GLIDE_SECONDS * sample_rate.max(1.0))).exp();
        self.current_ms += (target_ms - self.current_ms) * coeff;
        self.current_ms
    }
}

/// Time constant of [`TimeGlide`], in seconds.
const GLIDE_SECONDS: f32 = 0.02;

/// Draw the shared sync row: the toggle, the note-value pills when synced, and
/// the manual BPM knob when the control is free.
///
/// The editor has no view of the transport, so the row reports the note value
/// rather than a resolved tempo; the DSP side still prefers the host's tempo
/// whenever it reports one.
pub fn draw_sync_row(
    ui: &mut egui::Ui,
    setter: &ParamSetter,
    sync: &SyncParams,
    accent: egui::Color32,
) {
    ui.horizontal_wrapped(|ui| {
        ui::draw_toggle_button(ui, setter, &sync.sync, "Free", "Sync", accent, 62.0);
        if sync.is_synced() {
            for subdiv in Subdivision::ALL {
                draw_note_pill(ui, setter, &sync.note, subdiv, accent);
            }
        } else {
            ui::draw_knob(ui, "BPM", &sync.bpm, setter, accent, ui::KnobSize::compact());
        }
    });
}

fn draw_note_pill(
    ui: &mut egui::Ui,
    setter: &ParamSetter,
    param: &EnumParam<Subdivision>,
    subdiv: Subdivision,
    accent: egui::Color32,
) {
    let selected = param.value() == subdiv;
    let fill = if selected { accent } else { egui::Color32::from_rgb(34, 20, 64) };
    let text_color = if selected {
        egui::Color32::from_rgb(16, 8, 32)
    } else {
        egui::Color32::from_rgb(220, 206, 255)
    };
    let button =
        egui::Button::new(egui::RichText::new(subdiv.label()).size(10.0).color(text_color))
            .fill(fill)
            .stroke(egui::Stroke::new(1.0_f32, accent))
            .corner_radius(egui::CornerRadius::same(8));
    if ui.add_sized([36.0, 20.0], button).clicked() && !selected {
        setter.begin_set_parameter(param);
        setter.set_parameter(param, subdiv);
        setter.end_set_parameter(param);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rate of a twelve-division grid at 120 BPM: quarter = 2 Hz.
    #[test]
    fn note_values_map_to_the_expected_rates() {
        let at_120 = |subdiv| sync_rate_hz(120.0, subdiv);
        assert!((at_120(Subdivision::Whole) - 0.5).abs() < 1e-6);
        assert!((at_120(Subdivision::Half) - 1.0).abs() < 1e-6);
        assert!((at_120(Subdivision::Quarter) - 2.0).abs() < 1e-6);
        assert!((at_120(Subdivision::Eighth) - 4.0).abs() < 1e-6);
        assert!((at_120(Subdivision::Sixteenth) - 8.0).abs() < 1e-6);
        assert!((at_120(Subdivision::ThirtySecond) - 16.0).abs() < 1e-6);
    }

    /// Dotted and triplet values are one-and-a-half times and two-thirds of the
    /// plain value, which is what makes them useful on a delay.
    #[test]
    fn dotted_and_triplet_values_follow_the_musical_ratios() {
        let quarter = sync_ms(120.0, Subdivision::Quarter);
        assert!((sync_ms(120.0, Subdivision::QuarterDotted) - 1.5 * quarter).abs() < 1e-4);
        assert!((sync_ms(120.0, Subdivision::QuarterTriplet) - quarter * 2.0 / 3.0).abs() < 1e-4);
        assert!((sync_ms(120.0, Subdivision::EighthDotted) - 0.75 * quarter).abs() < 1e-4);
        assert!((sync_ms(120.0, Subdivision::EighthTriplet) - quarter / 3.0).abs() < 1e-4);
    }

    /// 120 BPM: a beat is 500 ms, so an eighth is 250 ms and a half is a second.
    #[test]
    fn note_values_map_to_the_expected_times() {
        assert!((sync_ms(120.0, Subdivision::Quarter) - 500.0).abs() < 1e-3);
        assert!((sync_ms(120.0, Subdivision::Eighth) - 250.0).abs() < 1e-3);
        assert!((sync_ms(120.0, Subdivision::Half) - 1_000.0).abs() < 1e-3);
        assert!((sync_ms(90.0, Subdivision::Quarter) - 666.666_7).abs() < 1e-2);
    }

    /// A synced control ignores its knob, and a free one ignores the grid.
    #[test]
    fn sync_switches_between_the_knob_and_the_grid() {
        let sync = SyncParams::new(Subdivision::Eighth);
        assert!(!sync.is_synced(), "sync must default to off");
        assert!((sync.rate_hz(3.5, Some(120.0)) - 3.5).abs() < 1e-6);
        assert!((sync.time_ms(420.0, Some(120.0)) - 420.0).abs() < 1e-6);
    }

    /// The host tempo wins; the manual knob only covers hosts that report none.
    #[test]
    fn host_tempo_takes_precedence_over_the_manual_knob() {
        let sync = SyncParams::new(Subdivision::Quarter);
        assert!((sync.tempo(Some(140.0)) - 140.0).abs() < 1e-6);
        assert!((sync.tempo(None) - DEFAULT_BPM).abs() < 1e-6);
        assert!((sync.tempo(Some(f32::NAN)) - DEFAULT_BPM).abs() < 1e-6);
        assert!((sync.rate_hz(1.0, Some(140.0)) - 1.0).abs() < 1e-6);
    }

    /// A nonsense host tempo must not produce an infinite or zero rate.
    #[test]
    fn absurd_tempos_stay_finite() {
        for bpm in [0.0, -4.0, 1e9, f32::NAN] {
            let rate = sync_rate_hz(bpm, Subdivision::Quarter);
            assert!(rate.is_finite() && rate > 0.0, "bpm {bpm} gave {rate}");
        }
    }

    /// The glide starts on its target and then moves toward a new one instead
    /// of jumping, so a subdivision change bends the delay rather than clicking.
    #[test]
    fn the_time_glide_moves_toward_the_target_without_jumping() {
        let sample_rate = 48_000.0;
        let mut glide = TimeGlide::default();
        assert!((glide.next(250.0, sample_rate) - 250.0).abs() < 1e-6);
        let first = glide.next(500.0, sample_rate);
        assert!(first > 250.0 && first < 260.0, "moved too far: {first}");
        let mut settled = first;
        for _ in 0..(sample_rate as usize / 4) {
            settled = glide.next(500.0, sample_rate);
        }
        assert!((settled - 500.0).abs() < 0.5, "never settled: {settled}");
    }
}
