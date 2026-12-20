//! FilterQueen — an 8-mode filter & EQ box. One `QueenMode` enum param
//! picks which stage chain runs; every mode is a verbatim copy of the source
//! pedal, whose crate has since been retired (see AGENTS.md, "Multifx boxes").
//!
//! Mode ↔ source pedal:
//! Auto-Wah ← funkysweep, Manual Wah ← treadle, LFO Filter ← filterdrift,
//! Env Filter ← filterfusion, Formant ← voxshape, 6-Band ← sixpack,
//! Para-EQ ← spectraq, Tilt ← seesaw.

use std::num::NonZeroU32;
use std::sync::Arc;

use nice_plug::prelude::*;
use pedal_shared::editor::{egui, pedal_editor, EditorState, PedalEguiEditor};
use pedal_shared::sync::{draw_sync_row, Subdivision, SyncParams};
use pedal_shared::ui::{self as pui, KnobSize};
use pedal_shared::units;
use pedal_shared::{db_to_gain, lerp, safety_limit};

pub mod render;
mod stages;
mod tilt_preview;

const MAX_CHANNELS: usize = 2;

/// The eight filter flavors in the box. The `#[id]`s freeze at first
/// release: they are what hosts store in automation lanes.
#[derive(Enum, Clone, Copy, PartialEq, Eq, Debug)]
pub enum QueenMode {
    #[id = "auto-wah"]
    AutoWah,
    #[id = "manual-wah"]
    ManualWah,
    #[id = "lfo-filter"]
    LfoFilter,
    #[id = "env-filter"]
    EnvFilter,
    #[id = "formant"]
    Formant,
    #[id = "six-band"]
    SixBand,
    #[id = "para-eq"]
    ParaEq,
    #[id = "tilt"]
    Tilt,
}

// The shared knob is normalized; only the free rate needs this mapping.
fn sweep_rate_hz(knob: f32, synced_hz: Option<f32>) -> f32 {
    synced_hz.unwrap_or(0.05 + knob * 7.95)
}

impl QueenMode {
    pub fn label(self) -> &'static str {
        match self {
            QueenMode::AutoWah => "Auto-Wah",
            QueenMode::ManualWah => "Manual Wah",
            QueenMode::LfoFilter => "LFO Filter",
            QueenMode::EnvFilter => "Env Filter",
            QueenMode::Formant => "Formant",
            QueenMode::SixBand => "6-Band",
            QueenMode::ParaEq => "Para-EQ",
            QueenMode::Tilt => "Tilt",
        }
    }

    pub fn all() -> [QueenMode; 8] {
        [
            QueenMode::AutoWah,
            QueenMode::ManualWah,
            QueenMode::LfoFilter,
            QueenMode::EnvFilter,
            QueenMode::Formant,
            QueenMode::SixBand,
            QueenMode::ParaEq,
            QueenMode::Tilt,
        ]
    }

    /// The Freq knob is the mode's primary position/cutoff control where
    /// the source has one (Env Filter and 6-Band do not).
    fn uses_freq(self) -> bool {
        !matches!(self, QueenMode::EnvFilter | QueenMode::SixBand)
    }

    /// The Res knob feeds Q/resonance on every mode except the two EQs
    /// that have no Q (6-Band, Tilt).
    fn uses_res(self) -> bool {
        !matches!(self, QueenMode::SixBand | QueenMode::Tilt)
    }

    /// Depth and Rate belong to the two swept filters.
    fn uses_sweep(self) -> bool {
        matches!(self, QueenMode::LfoFilter | QueenMode::EnvFilter)
    }

    /// Drive exists on the vocal-flavored modes.
    fn uses_drive(self) -> bool {
        matches!(self, QueenMode::AutoWah | QueenMode::Formant)
    }
}

/// The shared filter-shape selector. The three stages each carry their own
/// `FilterMode` type (2/4/3 variants); the box carries the union and every
/// arm converts, falling back to Band where the source lacks a shape.
#[derive(Enum, Clone, Copy, PartialEq, Eq, Debug)]
pub enum FilterKind {
    #[id = "band"]
    Band,
    #[id = "low"]
    Low,
    #[id = "high"]
    High,
    #[id = "notch"]
    Notch,
}

impl FilterKind {
    pub fn label(self) -> &'static str {
        match self {
            FilterKind::Band => "Band",
            FilterKind::Low => "Low",
            FilterKind::High => "High",
            FilterKind::Notch => "Notch",
        }
    }

    /// FunkySweep's wah only offers band/low.
    fn to_auto_wah(self) -> stages::auto_wah::FilterMode {
        match self {
            FilterKind::Low => stages::auto_wah::FilterMode::Low,
            _ => stages::auto_wah::FilterMode::Band,
        }
    }

    /// FilterDrift takes all four.
    fn to_drift(self) -> stages::drift::FilterMode {
        match self {
            FilterKind::Band => stages::drift::FilterMode::Band,
            FilterKind::Low => stages::drift::FilterMode::Low,
            FilterKind::High => stages::drift::FilterMode::High,
            FilterKind::Notch => stages::drift::FilterMode::Notch,
        }
    }

    /// FilterFusion has no notch.
    fn to_fusion(self) -> stages::fusion::FilterMode {
        match self {
            FilterKind::Low => stages::fusion::FilterMode::Low,
            FilterKind::High => stages::fusion::FilterMode::High,
            _ => stages::fusion::FilterMode::Band,
        }
    }
}

pub struct FilterQueen {
    params: Arc<FilterQueenParams>,
    sample_rate: f32,
    /// Project tempo reported by the host, if it reports one.
    tempo: Option<f32>,
    channels: [ChannelState; MAX_CHANNELS],
    /// The mode the channel states were last reset for, so switching modes
    /// starts the new stage from silence instead of a stale tail.
    last_mode: QueenMode,
    /// Bypass crossfade weight: 1.0 = fully wet, 0.0 = fully dry.
    bypass_fade: f32,
    transition: pedal_shared::ModeTransition,
}

#[derive(Clone)]
struct ChannelState {
    auto_wah: stages::auto_wah::State,
    manual_wah: stages::manual_wah::State,
    drift: stages::drift::State,
    fusion: stages::fusion::State,
    formant: stages::formant::State,
    graphic: stages::graphic::State,
    eq3: stages::eq3::State,
    tilt: stages::tilt::State,
    safety_env: f32,
}

impl Default for ChannelState {
    fn default() -> Self {
        Self {
            auto_wah: stages::auto_wah::State::default(),
            manual_wah: stages::manual_wah::State::default(),
            drift: stages::drift::State::default(),
            fusion: stages::fusion::State::default(),
            formant: stages::formant::State::default(),
            graphic: stages::graphic::State::default(),
            eq3: stages::eq3::State::default(),
            tilt: stages::tilt::State::default(),
            safety_env: 0.0,
        }
    }
}

/// The smoothed knob values, read once per sample so every stage sees the
/// same values. Mix and Level live on the params directly — only `wet()`
/// reads them, next to where they are applied.
struct Knobs {
    freq: f32,
    res: f32,
    depth: f32,
    rate_hz: f32,
    drive: f32,
    attack: f32,
    release: f32,
    sens: f32,
    source: f32,
    morph: f32,
    g1: f32,
    g2: f32,
    g3: f32,
    g4: f32,
    g5: f32,
    g6: f32,
    low_db: f32,
    mid_db: f32,
    high_db: f32,
}

#[derive(Params)]
pub struct FilterQueenParams {
    #[id = "mode"]
    mode: EnumParam<QueenMode>,

    #[id = "bypass"]
    bypass: BoolParam,

    #[id = "freq"]
    freq: FloatParam,

    #[id = "res"]
    res: FloatParam,

    #[id = "depth"]
    depth: FloatParam,

    /// Sync toggle, note value, and fallback BPM for the modulation rate.
    #[nested]
    sync: SyncParams,

    #[id = "rate"]
    rate: FloatParam,

    #[id = "drive"]
    drive: FloatParam,

    #[id = "mix"]
    mix: FloatParam,

    #[id = "level-db"]
    level_db: FloatParam,

    #[id = "attack"]
    attack: FloatParam,

    #[id = "release"]
    release: FloatParam,

    #[id = "sens"]
    sens: FloatParam,

    #[id = "sweep-dir"]
    sweep_dir: EnumParam<stages::auto_wah::SweepDir>,

    #[id = "filter-kind"]
    filter_kind: EnumParam<FilterKind>,

    #[id = "shape"]
    shape: EnumParam<stages::drift::SweepShape>,

    #[id = "source"]
    source: FloatParam,

    #[id = "morph"]
    morph: FloatParam,

    #[id = "g1"]
    g1: FloatParam,

    #[id = "g2"]
    g2: FloatParam,

    #[id = "g3"]
    g3: FloatParam,

    #[id = "g4"]
    g4: FloatParam,

    #[id = "g5"]
    g5: FloatParam,

    #[id = "g6"]
    g6: FloatParam,

    #[id = "low-db"]
    low_db: FloatParam,

    #[id = "mid-db"]
    mid_db: FloatParam,

    #[id = "high-db"]
    high_db: FloatParam,

    #[persist = "editor-state"]
    editor_state: Arc<std::sync::RwLock<EditorState>>,
}

fn freq_param(default: f32) -> FloatParam {
    FloatParam::new("Freq", default, FloatRange::Linear { min: 0.0, max: 1.0 })
        .with_step_size(0.01)
        .with_smoother(SmoothingStyle::Linear(30.0))
}

fn tilt_setting(freq: f32) -> f32 {
    freq.clamp(0.0, 1.0) * 2.0 - 1.0
}

impl FilterQueenParams {
    /// Offscreen preview with Tilt selected and a non-flat setting.
    #[doc(hidden)]
    pub fn tilt_preview_params() -> Self {
        Self {
            mode: EnumParam::new("Mode", QueenMode::Tilt),
            freq: freq_param(0.86),
            ..Self::default()
        }
    }
}

impl Default for FilterQueenParams {
    fn default() -> Self {
        let linear = |min, max| FloatRange::Linear { min, max };
        let fader = |name| {
            FloatParam::new(name, 0.0, linear(-12.0, 12.0))
                .with_unit(" dB")
                .with_step_size(0.1)
                .with_smoother(SmoothingStyle::Linear(40.0))
                .with_value_to_string(formatters::v2s_f32_rounded(1))
        };
        Self {
            mode: EnumParam::new("Mode", QueenMode::AutoWah),
            bypass: BoolParam::new("Bypass", false),
            freq: freq_param(stages::auto_wah::DEFAULT_FREQ),
            res: FloatParam::new("Res", stages::auto_wah::DEFAULT_Q, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            depth: FloatParam::new("Depth", stages::drift::DEFAULT_DEPTH, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            sync: SyncParams::new(Subdivision::Eighth),
            rate: FloatParam::new("Rate", 0.3, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            drive: FloatParam::new("Drive", stages::auto_wah::DEFAULT_DRIVE, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            mix: FloatParam::new("Mix", stages::auto_wah::DEFAULT_MIX, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            level_db: FloatParam::new("Level", 0.0, linear(-12.0, 12.0))
                .with_unit(" dB")
                .with_step_size(0.1)
                .with_smoother(SmoothingStyle::Linear(50.0))
                .with_value_to_string(formatters::v2s_f32_rounded(1)),
            attack: FloatParam::new("Attack", stages::auto_wah::DEFAULT_ATTACK, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0))
                .with_value_to_string(units::ms_display(stages::auto_wah::attack_to_ms)),
            release: FloatParam::new(
                "Release",
                stages::auto_wah::DEFAULT_RELEASE,
                linear(0.0, 1.0),
            )
            .with_step_size(0.01)
            .with_smoother(SmoothingStyle::Linear(30.0))
            .with_value_to_string(units::ms_display(stages::auto_wah::release_to_ms)),
            sens: FloatParam::new("Sens", stages::auto_wah::DEFAULT_SENS, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            sweep_dir: EnumParam::new("Sweep", stages::auto_wah::SweepDir::Up),
            filter_kind: EnumParam::new("Shape", FilterKind::Band),
            shape: EnumParam::new("LFO Shape", stages::drift::SweepShape::Sine),
            source: FloatParam::new("Source", stages::fusion::DEFAULT_SOURCE, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            morph: FloatParam::new("Morph", stages::formant::DEFAULT_MORPH, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            g1: fader("Band 1"),
            g2: fader("Band 2"),
            g3: fader("Band 3"),
            g4: fader("Band 4"),
            g5: fader("Band 5"),
            g6: fader("Band 6"),
            low_db: FloatParam::new("Low", 0.0, linear(-12.0, 12.0))
                .with_unit(" dB")
                .with_step_size(0.1)
                .with_smoother(SmoothingStyle::Linear(40.0))
                .with_value_to_string(formatters::v2s_f32_rounded(1)),
            mid_db: FloatParam::new("Mid", 0.0, linear(-12.0, 12.0))
                .with_unit(" dB")
                .with_step_size(0.1)
                .with_smoother(SmoothingStyle::Linear(40.0))
                .with_value_to_string(formatters::v2s_f32_rounded(1)),
            high_db: FloatParam::new("High", 0.0, linear(-12.0, 12.0))
                .with_unit(" dB")
                .with_step_size(0.1)
                .with_smoother(SmoothingStyle::Linear(40.0))
                .with_value_to_string(formatters::v2s_f32_rounded(1)),
            editor_state: Arc::new(std::sync::RwLock::new(EditorState::new(980, 692))),
        }
    }
}

/// Fresh channel states. (No stage here needs a sample-rate prepare step,
/// so the argument exists to keep the box-family signature uniform.)
fn fresh_channels(_sample_rate: f32) -> [ChannelState; MAX_CHANNELS] {
    core::array::from_fn(|_| ChannelState::default())
}

impl Default for FilterQueen {
    fn default() -> Self {
        let sample_rate = 44_100.0;
        let queen = Self {
            params: Arc::new(FilterQueenParams::default()),
            sample_rate,
            tempo: None,
            channels: fresh_channels(sample_rate),
            last_mode: QueenMode::AutoWah,
            bypass_fade: 1.0,
            transition: Default::default(),
        };
        queen.snap_smoothers();
        queen
    }
}

impl FilterQueen {
    /// Snap every smoother to its default value. The host normally does
    /// this during `initialize()`; offline renders and unit tests have no
    /// host, and a smoother that never got its target sits at 0.0 forever
    /// (which silently turns the box into a dry passthrough).
    fn snap_smoothers(&self) {
        let params = &self.params;
        params.freq.smoothed.reset(params.freq.default_plain_value());
        params.res.smoothed.reset(params.res.default_plain_value());
        params.depth.smoothed.reset(params.depth.default_plain_value());
        params.rate.smoothed.reset(params.rate.default_plain_value());
        params.drive.smoothed.reset(params.drive.default_plain_value());
        params.mix.smoothed.reset(params.mix.default_plain_value());
        params.level_db.smoothed.reset(params.level_db.default_plain_value());
        params.attack.smoothed.reset(params.attack.default_plain_value());
        params.release.smoothed.reset(params.release.default_plain_value());
        params.sens.smoothed.reset(params.sens.default_plain_value());
        params.source.smoothed.reset(params.source.default_plain_value());
        params.morph.smoothed.reset(params.morph.default_plain_value());
        params.g1.smoothed.reset(params.g1.default_plain_value());
        params.g2.smoothed.reset(params.g2.default_plain_value());
        params.g3.smoothed.reset(params.g3.default_plain_value());
        params.g4.smoothed.reset(params.g4.default_plain_value());
        params.g5.smoothed.reset(params.g5.default_plain_value());
        params.g6.smoothed.reset(params.g6.default_plain_value());
        params.low_db.smoothed.reset(params.low_db.default_plain_value());
        params.mid_db.smoothed.reset(params.mid_db.default_plain_value());
        params.high_db.smoothed.reset(params.high_db.default_plain_value());
    }

    fn read_knobs(&self) -> Knobs {
        let params = &self.params;
        Knobs {
            freq: params.freq.smoothed.next(),
            res: params.res.smoothed.next(),
            depth: params.depth.smoothed.next(),
            rate_hz: sweep_rate_hz(
                params.rate.smoothed.next(),
                params.sync.synced_rate_hz(self.tempo),
            ),
            drive: params.drive.smoothed.next(),
            attack: params.attack.smoothed.next(),
            release: params.release.smoothed.next(),
            sens: params.sens.smoothed.next(),
            source: params.source.smoothed.next(),
            morph: params.morph.smoothed.next(),
            g1: params.g1.smoothed.next(),
            g2: params.g2.smoothed.next(),
            g3: params.g3.smoothed.next(),
            g4: params.g4.smoothed.next(),
            g5: params.g5.smoothed.next(),
            g6: params.g6.smoothed.next(),
            low_db: params.low_db.smoothed.next(),
            mid_db: params.mid_db.smoothed.next(),
            high_db: params.high_db.smoothed.next(),
        }
    }

    /// Reset every stage's state when the selected mode changes, so the
    /// newly selected stage starts from silence instead of a stale tail.
    fn sync_mode(&mut self, mode: QueenMode) {
        if mode != self.last_mode {
            self.channels = fresh_channels(self.sample_rate);
            self.last_mode = mode;
        }
    }

    /// Run one sample through the selected mode's stage chain. The shared
    /// macros map onto each stage's own params; stages that carry their
    /// own output trim get their neutral default because the box's Level
    /// knob is the single output trim.
    #[cfg(test)]
    fn dispatch(&mut self, mode: QueenMode, input: f32, channel_idx: usize) -> f32 {
        self.dispatch_channel(mode, input, channel_idx, &self.read_knobs())
    }

    fn dispatch_channel(
        &mut self,
        mode: QueenMode,
        input: f32,
        channel_idx: usize,
        k: &Knobs,
    ) -> f32 {
        let sample_rate = self.sample_rate;
        let params = &self.params;
        let side = if channel_idx == 0 { -1.0 } else { 1.0 };
        let channel = &mut self.channels[channel_idx];

        match mode {
            QueenMode::AutoWah => stages::auto_wah::process(
                input,
                &mut channel.auto_wah,
                side,
                &stages::auto_wah::Params {
                    sens: k.sens,
                    freq: k.freq,
                    q: k.res,
                    sweep_dir: params.sweep_dir.value(),
                    attack_ms: stages::auto_wah::attack_to_ms(k.attack),
                    release_ms: stages::auto_wah::release_to_ms(k.release),
                    mode: params.filter_kind.value().to_auto_wah(),
                    drive: k.drive,
                    mix: 1.0,
                },
                sample_rate,
            ),
            QueenMode::ManualWah => stages::manual_wah::process(
                input,
                &mut channel.manual_wah,
                &stages::manual_wah::Params { rock: k.freq, q: k.res, mix: 1.0 },
                sample_rate,
            ),
            QueenMode::LfoFilter => stages::drift::process(
                input,
                &mut channel.drift,
                &stages::drift::Params {
                    base: k.freq,
                    depth: k.depth,
                    rate_hz: k.rate_hz,
                    res: k.res,
                    mode: params.filter_kind.value().to_drift(),
                    shape: params.shape.value(),
                    mix: 1.0,
                },
                sample_rate,
            ),
            QueenMode::EnvFilter => stages::fusion::process(
                input,
                &mut channel.fusion,
                &stages::fusion::Params {
                    source: k.source,
                    attack_ms: stages::auto_wah::attack_to_ms(k.attack),
                    release_ms: stages::auto_wah::release_to_ms(k.release),
                    depth: k.depth,
                    rate_hz: k.rate_hz,
                    q: k.res,
                    mode: params.filter_kind.value().to_fusion(),
                    mix: 1.0,
                },
                sample_rate,
            ),
            QueenMode::Formant => stages::formant::process(
                input,
                &mut channel.formant,
                &stages::formant::Params {
                    vowel: k.freq,
                    q: k.res,
                    morph: k.morph,
                    drive: k.drive,
                    mix: 1.0,
                },
                sample_rate,
            ),
            QueenMode::SixBand => stages::graphic::process(
                input,
                &mut channel.graphic,
                &stages::graphic::Params { gains_db: [k.g1, k.g2, k.g3, k.g4, k.g5, k.g6] },
                sample_rate,
            ),
            QueenMode::ParaEq => stages::eq3::process(
                input,
                &mut channel.eq3,
                &stages::eq3::Params {
                    low_db: k.low_db,
                    // Log map across SpectraQ's 300..4000 Hz sweep range.
                    mid_freq_hz: 300.0 * (4_000.0f32 / 300.0).powf(k.freq),
                    mid_q: k.res,
                    mid_db: k.mid_db,
                    high_db: k.high_db,
                },
                sample_rate,
            ),
            QueenMode::Tilt => stages::tilt::process(
                input,
                &mut channel.tilt,
                &stages::tilt::Params { tilt: tilt_setting(k.freq) },
                sample_rate,
            ),
        }
    }

    /// The full effect path for one sample: state sync, stage dispatch,
    /// dry/wet mix, level trim, safety limit. Bypass crossfade happens
    /// above this, in `process()`.
    fn wet(&mut self, mode: QueenMode, input: f32, channel_idx: usize) -> f32 {
        self.begin_frame(mode)(input, channel_idx)
    }

    /// Advance shared smoothers once, then apply the same settings to both channels.
    fn begin_frame(&mut self, mode: QueenMode) -> impl FnMut(f32, usize) -> f32 + '_ {
        self.sync_mode(mode);
        let mix = self.params.mix.smoothed.next();
        let gain = db_to_gain(self.params.level_db.smoothed.next());
        let knobs = self.read_knobs();
        move |input, channel_idx| {
            let out = self.dispatch_channel(mode, input, channel_idx, &knobs);
            let mixed = lerp(input, out, mix);
            safety_limit(mixed * gain, &mut self.channels[channel_idx].safety_env, 1.0, 0.9975)
        }
    }

    #[cfg(test)]
    fn process_one(&mut self, input: f32, channel_idx: usize) -> f32 {
        let mode = self.params.mode.value();
        self.wet(mode, input, channel_idx)
    }

    /// Advance the bypass crossfade one frame toward the target implied by
    /// `bypassed` (0.0 = dry, 1.0 = wet) and return the new weight. A ~5 ms
    /// linear ramp avoids an abrupt transition when toggling bypass.
    fn fade_step(&mut self, bypassed: bool) -> f32 {
        let target = if bypassed { 0.0 } else { 1.0 };
        let step = 1.0 / (0.005 * self.sample_rate.max(1.0));
        if self.bypass_fade < target {
            self.bypass_fade = (self.bypass_fade + step).min(target);
        } else if self.bypass_fade > target {
            self.bypass_fade = (self.bypass_fade - step).max(target);
        }
        self.bypass_fade
    }

    /// Linear crossfade between dry and wet.
    fn mix(dry: f32, wet: f32, fade: f32) -> f32 {
        dry + fade * (wet - dry)
    }
}

impl Plugin for FilterQueen {
    const NAME: &'static str = "FilterQueen";
    const VENDOR: &'static str = "David J. Haggerty";
    const URL: &'static str = "https://github.com/davidhaggerty/rust_vst";
    const EMAIL: &'static str = "";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");

    const AUDIO_IO_LAYOUTS: &'static [AudioIOLayout] = &[AudioIOLayout {
        main_input_channels: NonZeroU32::new(2),
        main_output_channels: NonZeroU32::new(2),
        aux_input_ports: &[],
        aux_output_ports: &[],
        names: PortNames::const_default(),
    }];

    const MIDI_INPUT: MidiConfig = MidiConfig::None;
    const MIDI_OUTPUT: MidiConfig = MidiConfig::None;
    const SAMPLE_ACCURATE_AUTOMATION: bool = true;

    type Editor = PedalEguiEditor;
    type SysExMessage = ();
    type BackgroundTask = ();

    fn params(&self) -> Arc<dyn Params> {
        self.params.clone()
    }

    fn editor(&mut self, _async_executor: AsyncExecutor<Self>) -> Option<Self::Editor> {
        let editor_state = self.params.editor_state.read().unwrap().state();
        let params = self.params.clone();

        pedal_editor(editor_state, move |ui, setter| {
            draw_ui(ui, setter, &params);
        })
    }

    fn activate(
        &mut self,
        _audio_io_layout: &AudioIOLayout,
        buffer_config: &BufferConfig,
        _context: &mut impl ActivateContext<Self>,
    ) -> bool {
        self.sample_rate = buffer_config.sample_rate;
        self.reset();
        true
    }

    fn reset(&mut self) {
        self.transition = Default::default();
        self.channels = fresh_channels(self.sample_rate);
    }

    fn process(
        &mut self,
        buffer: &mut Buffer,
        _aux: &mut AuxiliaryBuffers,
        context: &mut impl ProcessContext<Self>,
    ) -> ProcessStatus {
        self.tempo = context.transport().tempo.map(|tempo| tempo as f32);
        let mode = self.params.mode.value();
        let bypassed = self.params.bypass.value();
        if let [left, right, ..] = buffer.as_slice() {
            for (l, r) in left.iter_mut().zip(right.iter_mut()) {
                let (wl, wr) = render::render_frame(self, mode, *l, *r);
                let fade = self.fade_step(bypassed);
                *l = Self::mix(*l, wl, fade);
                *r = Self::mix(*r, wr, fade);
            }
        }
        ProcessStatus::Normal
    }
}

/// Draw FilterQueen's editor into `ui`.
///
/// The single copy of the drawing code: `Plugin::editor` wraps this in
/// the host's editor closure, and `ui_shots` paints it offscreen through
/// the same function, so a screenshot cannot drift from what the plugin
/// actually draws.
pub fn draw_ui(ui: &mut egui::Ui, setter: &ParamSetter, params: &FilterQueenParams) {
    pui::Palette::treadle().apply(ui.ctx());
    let accent = egui::Color32::from_rgb(255, 170, 120);
    let background = egui::Color32::from_rgb(20, 17, 24);
    let band = egui::Color32::from_rgb(35, 29, 44);

    egui::CentralPanel::default()
        .frame(egui::Frame::default().fill(background).inner_margin(egui::Margin::same(16)))
        .show(ui, |ui| {
            let rect = ui.max_rect();
            let painter = ui.painter();
            let top_band =
                egui::Rect::from_min_max(rect.min, egui::pos2(rect.max.x, rect.min.y + 76.0));
            painter.rect_filled(rect, 14.0, background);
            painter.rect_filled(top_band, 14.0, band);
            painter.line_segment(
                [
                    egui::pos2(rect.min.x + 8.0, rect.min.y + 76.0),
                    egui::pos2(rect.max.x - 8.0, rect.min.y + 76.0),
                ],
                egui::Stroke::new(1.6_f32, accent),
            );

            pui::Scenery::synth_grid(accent).paint(ui, rect);
            let mode = params.mode.value();
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.heading(egui::RichText::new("FILTER QUEEN").color(accent).size(26.0));
                    ui.label(
                        egui::RichText::new("8-Mode Filter & EQ Station")
                            .size(12.0)
                            .color(egui::Color32::from_rgb(232, 222, 240)),
                    );
                });
                let preview = pui::Preview::Mix(params.mix.value());
                pui::draw_header_controls(ui, setter, &params.bypass, preview, accent);
            });
            ui.add_space(6.0);

            pui::draw_mode_tabs(
                ui,
                setter,
                &params.mode,
                QueenMode::all(),
                QueenMode::label,
                accent,
            );
            ui.add_space(8.0);

            ui.columns(2, |cols| {
                pui::draw_group(&mut cols[0], "FILTER", accent, |ui| {
                    ui.horizontal(|ui| {
                        ui.add_enabled_ui(mode.uses_freq(), |ui| {
                            pui::draw_knob(
                                ui,
                                "Freq",
                                &params.freq,
                                setter,
                                accent,
                                KnobSize::large(),
                            );
                        });
                        ui.add_enabled_ui(mode.uses_res(), |ui| {
                            pui::draw_knob(
                                ui,
                                "Res",
                                &params.res,
                                setter,
                                accent,
                                KnobSize::medium(),
                            );
                        });
                    });
                    ui.add_space(4.0);
                    if mode.uses_sweep() {
                        draw_sync_row(ui, setter, &params.sync, accent);
                    }
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.add_enabled_ui(mode.uses_sweep(), |ui| {
                            pui::draw_knob(
                                ui,
                                "Depth",
                                &params.depth,
                                setter,
                                accent,
                                KnobSize::medium(),
                            );
                        });
                        ui.add_enabled_ui(mode.uses_sweep() && !params.sync.is_synced(), |ui| {
                            pui::draw_knob(
                                ui,
                                "Rate",
                                &params.rate,
                                setter,
                                accent,
                                KnobSize::medium(),
                            );
                        });
                        ui.add_enabled_ui(mode.uses_drive(), |ui| {
                            pui::draw_knob(
                                ui,
                                "Drive",
                                &params.drive,
                                setter,
                                accent,
                                KnobSize::medium(),
                            );
                        });
                    });
                });

                pui::draw_group(&mut cols[1], "OUTPUT", accent, |ui| {
                    ui.horizontal(|ui| {
                        pui::draw_knob(ui, "Mix", &params.mix, setter, accent, KnobSize::medium());
                        pui::draw_knob(
                            ui,
                            "Level",
                            &params.level_db,
                            setter,
                            accent,
                            KnobSize::medium(),
                        );
                    });
                });
            });
            ui.add_space(6.0);

            pui::draw_group(ui, "MODE EXTRAS", accent, |ui| {
                draw_extras(ui, setter, params, mode, accent);
            });
        });
}

impl ClapPlugin for FilterQueen {
    const CLAP_ID: &'static str = "com.dhaggerty.filterqueen";
    const CLAP_DESCRIPTION: Option<&'static str> =
        Some("FilterQueen: an 8-mode filter and EQ multi-effect box");
    const CLAP_MANUAL_URL: Option<&'static str> = None;
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] =
        &[ClapFeature::AudioEffect, ClapFeature::Stereo, ClapFeature::Filter];
}

impl Vst3Plugin for FilterQueen {
    const VST3_CLASS_ID: [u8; 16] = *b"DhagFiltQueen100";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] =
        &[Vst3SubCategory::Fx, Vst3SubCategory::Filter];
}

nice_export_clap!(FilterQueen);
nice_export_vst3!(FilterQueen);

// ---------------------------------------------------------------------------
// UI helpers
// ---------------------------------------------------------------------------

/// Compact button row for an enum param.
fn draw_enum_row<T: Enum + PartialEq + Copy + 'static>(
    ui: &mut egui::Ui,
    setter: &ParamSetter,
    param: &EnumParam<T>,
    variants: &[(T, &'static str)],
    accent: egui::Color32,
) {
    ui.horizontal_wrapped(|ui| {
        for &(value, label) in variants {
            let selected = param.value() == value;
            let text = egui::RichText::new(label).size(10.0).color(if selected {
                egui::Color32::from_rgb(20, 17, 24)
            } else {
                egui::Color32::from_rgb(232, 222, 240)
            });
            let button = egui::Button::new(text)
                .fill(if selected { accent } else { egui::Color32::from_rgb(35, 29, 44) })
                .min_size(egui::vec2(44.0, 22.0));
            if ui.add(button).clicked() {
                setter.begin_set_parameter(param);
                setter.set_parameter(param, value);
                setter.end_set_parameter(param);
            }
            ui.add_space(2.0);
        }
    });
}

fn hint(text: &str) -> egui::RichText {
    egui::RichText::new(text).size(11.0).color(egui::Color32::from_rgb(130, 100, 140))
}

/// The active mode's extra controls. Only the knobs the selected stage
/// actually reads are shown; the params themselves always exist so their
/// IDs stay frozen.
fn draw_extras(
    ui: &mut egui::Ui,
    setter: &ParamSetter,
    params: &FilterQueenParams,
    mode: QueenMode,
    accent: egui::Color32,
) {
    use stages::auto_wah::SweepDir;
    use stages::drift::SweepShape;

    let kind_all: [(FilterKind, &'static str); 4] = [
        (FilterKind::Band, "Band"),
        (FilterKind::Low, "Low"),
        (FilterKind::High, "High"),
        (FilterKind::Notch, "Notch"),
    ];
    let kind_wah: [(FilterKind, &'static str); 2] =
        [(FilterKind::Band, "Band"), (FilterKind::Low, "Low")];
    let kind_fusion: [(FilterKind, &'static str); 3] =
        [(FilterKind::Band, "Band"), (FilterKind::Low, "Low"), (FilterKind::High, "High")];

    match mode {
        QueenMode::AutoWah => {
            ui.horizontal_wrapped(|ui| {
                pui::draw_knob(ui, "Sens", &params.sens, setter, accent, KnobSize::medium());
                pui::draw_knob(ui, "Attack", &params.attack, setter, accent, KnobSize::medium());
                pui::draw_knob(ui, "Release", &params.release, setter, accent, KnobSize::medium());
            });
            let dirs = [(SweepDir::Up, "Up"), (SweepDir::Down, "Down"), (SweepDir::Both, "Both")];
            draw_enum_row(ui, setter, &params.sweep_dir, &dirs, accent);
            draw_enum_row(ui, setter, &params.filter_kind, &kind_wah, accent);
        }
        QueenMode::ManualWah => {
            ui.label(hint("Freq rocks the treadle; Res sets the peak"));
        }
        QueenMode::LfoFilter => {
            draw_enum_row(ui, setter, &params.filter_kind, &kind_all, accent);
            let shapes = [
                (SweepShape::Sine, "Sine"),
                (SweepShape::Triangle, "Tri"),
                (SweepShape::SampleHold, "S&H"),
            ];
            draw_enum_row(ui, setter, &params.shape, &shapes, accent);
        }
        QueenMode::EnvFilter => {
            draw_enum_row(ui, setter, &params.filter_kind, &kind_fusion, accent);
            ui.horizontal_wrapped(|ui| {
                pui::draw_knob(ui, "Source", &params.source, setter, accent, KnobSize::medium());
                pui::draw_knob(ui, "Attack", &params.attack, setter, accent, KnobSize::medium());
                pui::draw_knob(ui, "Release", &params.release, setter, accent, KnobSize::medium());
            });
            ui.label(hint("Source: envelope to LFO"));
        }
        QueenMode::Formant => {
            ui.horizontal_wrapped(|ui| {
                pui::draw_knob(ui, "Morph", &params.morph, setter, accent, KnobSize::medium());
            });
            ui.label(hint("Freq picks the vowel, Res the formant peak"));
        }
        QueenMode::SixBand => {
            ui.horizontal_wrapped(|ui| {
                pui::draw_knob(ui, "100", &params.g1, setter, accent, KnobSize::compact());
                pui::draw_knob(ui, "200", &params.g2, setter, accent, KnobSize::compact());
                pui::draw_knob(ui, "400", &params.g3, setter, accent, KnobSize::compact());
                pui::draw_knob(ui, "800", &params.g4, setter, accent, KnobSize::compact());
                pui::draw_knob(ui, "1.6k", &params.g5, setter, accent, KnobSize::compact());
                pui::draw_knob(ui, "3.2k", &params.g6, setter, accent, KnobSize::compact());
            });
        }
        QueenMode::ParaEq => {
            ui.horizontal_wrapped(|ui| {
                pui::draw_knob(ui, "Low", &params.low_db, setter, accent, KnobSize::medium());
                pui::draw_knob(ui, "Mid", &params.mid_db, setter, accent, KnobSize::medium());
                pui::draw_knob(ui, "High", &params.high_db, setter, accent, KnobSize::medium());
            });
            ui.label(hint("Freq sweeps the mid band, Res its Q"));
        }
        QueenMode::Tilt => {
            ui.label(hint("Freq tilts the balance: left = dark, right = bright"));
            tilt_preview::draw(ui, tilt_setting(params.freq.value()), params.mix.value(), accent);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tempo_grid_rate_bypasses_the_normalized_knob_mapping() {
        let quarter_note_hz = pedal_shared::sync::sync_rate_hz(120.0, Subdivision::Quarter);
        assert_eq!(sweep_rate_hz(0.0, Some(quarter_note_hz)), 2.0);
        assert_eq!(sweep_rate_hz(1.0, Some(quarter_note_hz)), 2.0);
        assert_eq!(sweep_rate_hz(0.0, None), 0.05);
        assert!((sweep_rate_hz(1.0, None) - 8.0).abs() < 1e-6);
    }

    fn input_sine(i: usize) -> f32 {
        0.9 * (std::f32::consts::TAU * 220.0 * i as f32 / 48_000.0).sin()
    }

    /// A box running at 48 kHz with fresh states and snapped smoothers.
    fn box_at_48k() -> FilterQueen {
        FilterQueen {
            sample_rate: 48_000.0,
            channels: fresh_channels(48_000.0),
            ..FilterQueen::default()
        }
    }

    #[test]
    fn every_mode_output_stays_bounded() {
        for mode in QueenMode::all() {
            let mut queen = box_at_48k();
            for i in 0..48_000 {
                let out = queen.wet(mode, input_sine(i), i % 2);
                assert!(out.abs() <= 2.1, "{:?} output ran away: {out}", mode);
            }
        }
    }

    #[test]
    fn every_mode_produces_signal() {
        // Guards against a mis-wired dispatch arm passing the bound test
        // by simply outputting silence.
        for mode in QueenMode::all() {
            let mut queen = box_at_48k();
            let mut energy = 0.0f32;
            for i in 0..48_000 {
                let out = queen.wet(mode, input_sine(i), i % 2);
                energy += out * out;
            }
            let rms = (energy / 48_000.0f32).sqrt();
            assert!(rms > 1e-3, "{:?} came out silent (rms {rms})", mode);
        }
    }

    #[test]
    fn mode_switch_starts_from_silence() {
        // Run the Env Filter hard so its followers are charged, then
        // simulate the mode switch (sync_mode is what process_one calls
        // when params.mode changes) and confirm the stage behaves like a
        // never-used box. The param layer is host-owned, so the test
        // drives the switch mechanism directly.
        let mut switched = box_at_48k();
        for i in 0..48_000 {
            // wet() routes through sync_mode the way process() does, so
            // last_mode lands on EnvFilter (dispatch alone would leave it
            // at the default and the reset would never fire).
            let _ = switched.wet(QueenMode::EnvFilter, input_sine(i), 0);
        }
        switched.sync_mode(QueenMode::Formant);
        let after_switch = switched.dispatch(QueenMode::EnvFilter, 0.5, 0);

        let mut fresh = box_at_48k();
        let first = fresh.dispatch(QueenMode::EnvFilter, 0.5, 0);

        assert!(
            (after_switch - first).abs() < 1e-6,
            "stale state survived the mode switch: {after_switch} vs {first}"
        );
    }

    #[test]
    fn bypass_fade_is_click_free() {
        // Drive the effect hard so |wet - dry| is large — exactly when a
        // hard bypass switch clicks the loudest. Ported from the
        // tube-screamer crate, where the fade was born.
        let run = |stomp: Option<(usize, usize)>| -> (f32, f32, f32) {
            let mut queen = box_at_48k();
            let mut prev = 0.0f32;
            let mut max_delta = 0.0f32;
            let mut min_fade = 1.0f32;
            let mut end_fade = 0.0f32;
            for i in 0..2_400 {
                let input = 0.5 * (std::f32::consts::TAU * 220.0 * i as f32 / 48_000.0).sin();
                let wet = queen.process_one(input, 0);
                let stomped = match stomp {
                    Some((a, b)) => i >= a && i < b,
                    None => false,
                };
                let fade = queen.fade_step(stomped);
                min_fade = min_fade.min(fade);
                let out = FilterQueen::mix(input, wet, fade);
                max_delta = max_delta.max((out - prev).abs());
                prev = out;
                end_fade = fade;
            }
            (max_delta, min_fade, end_fade)
        };

        let (clean_max, _, _) = run(None);
        let (stomp_max, stomp_min_fade, stomp_end_fade) = run(Some((480, 1_440)));

        assert!(
            stomp_max <= clean_max + 0.02,
            "bypass click: stomp delta {stomp_max} vs clean {clean_max}"
        );
        assert_eq!(stomp_min_fade, 0.0);
        assert_eq!(stomp_end_fade, 1.0);
    }
}

#[cfg(test)]
mod param_audit {
    use super::*;

    /// Every parameter this pedal declares, checked for a range that lies.
    #[test]
    fn params_are_honest() {
        pedal_shared::param_audit::assert_params_are_honest(&FilterQueenParams::default());
    }
}
