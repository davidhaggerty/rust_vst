//! PitchWitch — a 5-mode pitch box. One `WitchMode` enum param picks which
//! stage chain runs; every mode is a verbatim copy of the source pedal,
//! whose crate has since been retired (see AGENTS.md, "Multifx boxes").
//!
//! Mode ↔ source pedal:
//! Shift ← overtone, Harmonize ← harmoduo, Tape-Stop ← tailspin,
//! Bend ← bendup, Sub-Octave ← subwave.

use std::num::NonZeroU32;
use std::sync::Arc;

use nice_plug::prelude::*;
use pedal_shared::editor::{egui, pedal_editor, EditorState, PedalEguiEditor};
use pedal_shared::ui::{self as pui, KnobSize};
use pedal_shared::units;
use pedal_shared::{db_to_gain, lerp, safety_limit};

pub mod render;
mod stages;

const MAX_CHANNELS: usize = 2;

/// The five pitch flavors in the box. The `#[id]`s freeze at first
/// release: they are what hosts store in automation lanes.
#[derive(Enum, Clone, Copy, PartialEq, Eq, Debug)]
pub enum WitchMode {
    #[id = "shift"]
    Shift,
    #[id = "harmonize"]
    Harmonize,
    #[id = "tape-stop"]
    TapeStop,
    #[id = "bend"]
    Bend,
    #[id = "sub-octave"]
    SubOctave,
}

impl WitchMode {
    pub fn label(self) -> &'static str {
        match self {
            WitchMode::Shift => "Shift",
            WitchMode::Harmonize => "Harmonize",
            WitchMode::TapeStop => "Tape-Stop",
            WitchMode::Bend => "Bend",
            WitchMode::SubOctave => "Sub-Octave",
        }
    }

    pub fn all() -> [WitchMode; 5] {
        [
            WitchMode::Shift,
            WitchMode::Harmonize,
            WitchMode::TapeStop,
            WitchMode::Bend,
            WitchMode::SubOctave,
        ]
    }

    /// The Shift knob is the interval control on these modes.
    fn uses_shift(self) -> bool {
        matches!(self, WitchMode::Shift | WitchMode::Harmonize | WitchMode::Bend)
    }

    /// The Depth knob is the dive target on Tape-Stop and the sub amount
    /// on Sub-Octave.
    fn uses_depth(self) -> bool {
        matches!(self, WitchMode::TapeStop | WitchMode::SubOctave)
    }
}

pub struct PitchWitch {
    params: Arc<PitchWitchParams>,
    sample_rate: f32,
    channels: [ChannelState; MAX_CHANNELS],
    /// The mode the channel states were last reset for, so switching modes
    /// starts the new stage from silence instead of a stale buffer.
    last_mode: WitchMode,
    /// Bypass crossfade weight: 1.0 = fully wet, 0.0 = fully dry.
    bypass_fade: f32,
    transition: pedal_shared::ModeTransition,
}

#[derive(Clone)]
struct ChannelState {
    pitch: stages::pitch::State,
    duo: stages::duo::State,
    dive: stages::dive::State,
    glide: stages::glide::State,
    sub: stages::sub::State,
    safety_env: f32,
}

impl ChannelState {
    /// Channel state at `sample_rate`. Every shifter ring here holds a
    /// *duration*, so the rate has to reach the stage constructors; `sub` is
    /// rate-free.
    fn new(sample_rate: f32) -> Self {
        Self {
            pitch: stages::pitch::State::new(sample_rate),
            duo: stages::duo::State::new(sample_rate),
            dive: stages::dive::State::new(sample_rate),
            glide: stages::glide::State::new(sample_rate),
            sub: stages::sub::State::default(),
            safety_env: 0.0,
        }
    }
}

impl Default for ChannelState {
    fn default() -> Self {
        Self::new(pedal_shared::TUNING_RATE)
    }
}

/// The smoothed knob values, read once per sample so every stage sees the
/// same values. Mix and Level live on the params directly — only `wet()`
/// reads them, next to where they are applied.
struct Knobs {
    shift: f32,
    depth: f32,
    cents: f32,
    width: f32,
    shift_b: f32,
    level_a: f32,
    level_b: f32,
    drop: f32,
    rise: f32,
    fall: f32,
    tone: f32,
}

#[derive(Params)]
pub struct PitchWitchParams {
    #[id = "mode"]
    mode: EnumParam<WitchMode>,

    #[id = "bypass"]
    bypass: BoolParam,

    #[id = "shift"]
    shift: FloatParam,

    #[id = "depth"]
    depth: FloatParam,

    #[id = "mix"]
    mix: FloatParam,

    #[id = "level-db"]
    level_db: FloatParam,

    #[id = "cents"]
    cents: FloatParam,

    #[id = "width"]
    width: FloatParam,

    #[id = "shift-b"]
    shift_b: FloatParam,

    #[id = "level-a"]
    level_a: FloatParam,

    #[id = "level-b"]
    level_b: FloatParam,

    #[id = "dive"]
    dive: BoolParam,

    #[id = "drop"]
    drop: FloatParam,

    #[id = "rise"]
    rise: FloatParam,

    #[id = "bend"]
    bend: BoolParam,

    #[id = "fall"]
    fall: FloatParam,

    #[id = "tone"]
    tone: FloatParam,

    #[persist = "editor-state"]
    editor_state: Arc<std::sync::RwLock<EditorState>>,
}

impl Default for PitchWitchParams {
    fn default() -> Self {
        let linear = |min, max| FloatRange::Linear { min, max };
        Self {
            mode: EnumParam::new("Mode", WitchMode::Shift),
            bypass: BoolParam::new("Bypass", false),
            shift: FloatParam::new(
                "Shift",
                (stages::pitch::DEFAULT_SHIFT_ST + 12.0) / 24.0,
                linear(0.0, 1.0),
            )
            .with_step_size(0.01)
            .with_smoother(SmoothingStyle::Linear(30.0)),
            depth: FloatParam::new("Depth", stages::dive::DEFAULT_DEPTH, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            mix: FloatParam::new("Mix", stages::duo::DEFAULT_MIX, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            level_db: FloatParam::new("Level", 0.0, linear(-12.0, 12.0))
                .with_unit(" dB")
                .with_step_size(0.1)
                .with_smoother(SmoothingStyle::Linear(50.0))
                .with_value_to_string(formatters::v2s_f32_rounded(1)),
            cents: FloatParam::new("Cents", stages::pitch::DEFAULT_CENTS, linear(-50.0, 50.0))
                .with_step_size(0.5)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            width: FloatParam::new("Width", stages::pitch::DEFAULT_WIDTH, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            shift_b: FloatParam::new(
                "Shift B",
                stages::duo::DEFAULT_SHIFT_B_ST,
                linear(-12.0, 12.0),
            )
            .with_step_size(0.1)
            .with_smoother(SmoothingStyle::Linear(30.0)),
            level_a: FloatParam::new("Voice A", stages::duo::DEFAULT_LEVEL_A, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            level_b: FloatParam::new("Voice B", stages::duo::DEFAULT_LEVEL_B, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            dive: BoolParam::new("Dive", false),
            drop: FloatParam::new("Drop", stages::dive::DEFAULT_DROP, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0))
                .with_value_to_string(units::secs_display(stages::dive::drop_to_sec)),
            rise: FloatParam::new("Rise", stages::dive::DEFAULT_RISE, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0))
                .with_value_to_string(units::secs_display(stages::glide::rise_to_sec)),
            bend: BoolParam::new("Bend", false),
            fall: FloatParam::new("Fall", stages::glide::DEFAULT_FALL, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0))
                .with_value_to_string(units::secs_display(stages::glide::fall_to_sec)),
            tone: FloatParam::new("Tone", stages::sub::DEFAULT_TONE, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            editor_state: Arc::new(std::sync::RwLock::new(EditorState::new(940, 632))),
        }
    }
}

/// Fresh channel states at `sample_rate` — the shifter rings are sized in
/// time, so the argument is what makes 96 kHz behave like 48 kHz.
fn fresh_channels(sample_rate: f32) -> [ChannelState; MAX_CHANNELS] {
    core::array::from_fn(|_| ChannelState::new(sample_rate))
}

impl Default for PitchWitch {
    fn default() -> Self {
        let sample_rate = 44_100.0;
        let witch = Self {
            params: Arc::new(PitchWitchParams::default()),
            sample_rate,
            channels: fresh_channels(sample_rate),
            last_mode: WitchMode::Shift,
            bypass_fade: 1.0,
            transition: Default::default(),
        };
        witch.snap_smoothers();
        witch
    }
}

impl PitchWitch {
    /// Snap every smoother to its default value. The host normally does
    /// this during `initialize()`; offline renders and unit tests have no
    /// host, and a smoother that never got its target sits at 0.0 forever
    /// (which silently turns the box into a dry passthrough).
    fn snap_smoothers(&self) {
        let params = &self.params;
        params.shift.smoothed.reset(params.shift.default_plain_value());
        params.depth.smoothed.reset(params.depth.default_plain_value());
        params.mix.smoothed.reset(params.mix.default_plain_value());
        params.level_db.smoothed.reset(params.level_db.default_plain_value());
        params.cents.smoothed.reset(params.cents.default_plain_value());
        params.width.smoothed.reset(params.width.default_plain_value());
        params.shift_b.smoothed.reset(params.shift_b.default_plain_value());
        params.level_a.smoothed.reset(params.level_a.default_plain_value());
        params.level_b.smoothed.reset(params.level_b.default_plain_value());
        params.drop.smoothed.reset(params.drop.default_plain_value());
        params.rise.smoothed.reset(params.rise.default_plain_value());
        params.fall.smoothed.reset(params.fall.default_plain_value());
        params.tone.smoothed.reset(params.tone.default_plain_value());
    }

    fn read_knobs(&self) -> Knobs {
        let params = &self.params;
        Knobs {
            shift: params.shift.smoothed.next(),
            depth: params.depth.smoothed.next(),
            cents: params.cents.smoothed.next(),
            width: params.width.smoothed.next(),
            shift_b: params.shift_b.smoothed.next(),
            level_a: params.level_a.smoothed.next(),
            level_b: params.level_b.smoothed.next(),
            drop: params.drop.smoothed.next(),
            rise: params.rise.smoothed.next(),
            fall: params.fall.smoothed.next(),
            tone: params.tone.smoothed.next(),
        }
    }

    /// Reset every stage's state when the selected mode changes, so the
    /// newly selected stage starts from silence instead of a stale buffer.
    fn sync_mode(&mut self, mode: WitchMode) {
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
    fn dispatch(&mut self, mode: WitchMode, input: f32, channel_idx: usize) -> f32 {
        self.dispatch_channel(mode, input, channel_idx, &self.read_knobs())
    }

    fn dispatch_channel(
        &mut self,
        mode: WitchMode,
        input: f32,
        channel_idx: usize,
        k: &Knobs,
    ) -> f32 {
        let params = &self.params;
        let side = if channel_idx == 0 { -1.0 } else { 1.0 };
        let channel = &mut self.channels[channel_idx];

        match mode {
            WitchMode::Shift => {
                // OverTone detunes each channel by up to ±6 cents for a
                // widened field around the shifted voice (port of its lib).
                let channel_cents = side * k.width * 6.0;
                let ratio =
                    stages::pitch::ratio_from_st(k.shift * 24.0 - 12.0, k.cents + channel_cents);
                stages::pitch::process(input, &mut channel.pitch, ratio)
            }
            WitchMode::Harmonize => stages::duo::process(
                input,
                &mut channel.duo,
                &stages::duo::Params {
                    shift_a_st: k.shift * 24.0 - 12.0,
                    shift_b_st: k.shift_b,
                    level_a: k.level_a,
                    level_b: k.level_b,
                },
            ),
            WitchMode::TapeStop => stages::dive::process(
                input,
                &mut channel.dive,
                &stages::dive::Params {
                    dive: params.dive.value(),
                    depth: k.depth,
                    drop_s: stages::dive::drop_to_sec(k.drop),
                    rise_s: stages::dive::rise_to_sec(k.rise),
                },
                self.sample_rate,
            ),
            WitchMode::Bend => stages::glide::process(
                input,
                &mut channel.glide,
                &stages::glide::Params {
                    bend: params.bend.value(),
                    bend_st: 1.0 + k.shift * 11.0,
                    rise_s: stages::glide::rise_to_sec(k.rise),
                    fall_s: stages::glide::fall_to_sec(k.fall),
                },
                self.sample_rate,
            ),
            WitchMode::SubOctave => stages::sub::process(
                input,
                &mut channel.sub,
                &stages::sub::Params { blend: k.depth, tone: k.tone },
                self.sample_rate,
            ),
        }
    }

    /// The full effect path for one sample: state sync, stage dispatch,
    /// dry/wet mix, level trim, safety limit. Bypass crossfade happens
    /// above this, in `process()`.
    fn wet(&mut self, mode: WitchMode, input: f32, channel_idx: usize) -> f32 {
        self.begin_frame(mode)(input, channel_idx)
    }

    /// Advance shared smoothers once, then apply the same settings to both channels.
    fn begin_frame(&mut self, mode: WitchMode) -> impl FnMut(f32, usize) -> f32 + '_ {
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

impl Plugin for PitchWitch {
    const NAME: &'static str = "PitchWitch";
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
        _context: &mut impl ProcessContext<Self>,
    ) -> ProcessStatus {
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

/// Draw PitchWitch's editor into `ui`.
///
/// The single copy of the drawing code: `Plugin::editor` wraps this in
/// the host's editor closure, and `ui_shots` paints it offscreen through
/// the same function, so a screenshot cannot drift from what the plugin
/// actually draws.
pub fn draw_ui(ui: &mut egui::Ui, setter: &ParamSetter, params: &PitchWitchParams) {
    pui::Palette::harmony().apply(ui.ctx());
    let accent = egui::Color32::from_rgb(255, 205, 120);
    let background = egui::Color32::from_rgb(10, 24, 20);
    let band = egui::Color32::from_rgb(18, 40, 32);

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

            pui::Scenery::starfall(accent).paint(ui, rect);
            let mode = params.mode.value();
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.heading(egui::RichText::new("PITCH WITCH").color(accent).size(26.0));
                    ui.label(
                        egui::RichText::new("5-Mode Pitch Station")
                            .size(12.0)
                            .color(egui::Color32::from_rgb(226, 240, 230)),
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
                WitchMode::all(),
                WitchMode::label,
                accent,
            );
            ui.add_space(8.0);

            ui.columns(2, |cols| {
                pui::draw_group(&mut cols[0], "PITCH", accent, |ui| {
                    ui.horizontal(|ui| {
                        ui.add_enabled_ui(mode.uses_shift(), |ui| {
                            pui::draw_knob(
                                ui,
                                "Shift",
                                &params.shift,
                                setter,
                                accent,
                                KnobSize::large(),
                            );
                        });
                        ui.add_enabled_ui(mode.uses_depth(), |ui| {
                            pui::draw_knob(
                                ui,
                                "Depth",
                                &params.depth,
                                setter,
                                accent,
                                KnobSize::large(),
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

impl ClapPlugin for PitchWitch {
    const CLAP_ID: &'static str = "com.dhaggerty.pitchwitch";
    const CLAP_DESCRIPTION: Option<&'static str> =
        Some("PitchWitch: a 5-mode pitch multi-effect box");
    const CLAP_MANUAL_URL: Option<&'static str> = None;
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] =
        &[ClapFeature::AudioEffect, ClapFeature::Stereo, ClapFeature::PitchShifter];
}

impl Vst3Plugin for PitchWitch {
    const VST3_CLASS_ID: [u8; 16] = *b"DhagPitchWitch00";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] =
        &[Vst3SubCategory::Fx, Vst3SubCategory::PitchShift];
}

nice_export_clap!(PitchWitch);
nice_export_vst3!(PitchWitch);

// ---------------------------------------------------------------------------
// UI helpers
// ---------------------------------------------------------------------------

/// The active mode's extra controls. Only the knobs the selected stage
/// actually reads are shown; the params themselves always exist so their
/// IDs stay frozen.
fn draw_extras(
    ui: &mut egui::Ui,
    setter: &ParamSetter,
    params: &PitchWitchParams,
    mode: WitchMode,
    accent: egui::Color32,
) {
    match mode {
        WitchMode::Shift => {
            ui.horizontal_wrapped(|ui| {
                pui::draw_knob(ui, "Cents", &params.cents, setter, accent, KnobSize::medium());
                pui::draw_knob(ui, "Width", &params.width, setter, accent, KnobSize::medium());
            });
        }
        WitchMode::Harmonize => {
            ui.horizontal_wrapped(|ui| {
                pui::draw_knob(ui, "Shift B", &params.shift_b, setter, accent, KnobSize::medium());
                pui::draw_knob(ui, "Voice A", &params.level_a, setter, accent, KnobSize::medium());
                pui::draw_knob(ui, "Voice B", &params.level_b, setter, accent, KnobSize::medium());
            });
        }
        WitchMode::TapeStop => {
            ui.horizontal_wrapped(|ui| {
                pui::draw_mode_toggle(
                    ui,
                    setter,
                    &params.dive,
                    "Tape-Stop: Off",
                    "Tape-Stop: On",
                    accent,
                );
                pui::draw_knob(ui, "Drop", &params.drop, setter, accent, KnobSize::medium());
                pui::draw_knob(ui, "Rise", &params.rise, setter, accent, KnobSize::medium());
            });
        }
        WitchMode::Bend => {
            ui.horizontal_wrapped(|ui| {
                pui::draw_mode_toggle(ui, setter, &params.bend, "Bend: Off", "Bend: On", accent);
                pui::draw_knob(ui, "Rise", &params.rise, setter, accent, KnobSize::medium());
                pui::draw_knob(ui, "Fall", &params.fall, setter, accent, KnobSize::medium());
            });
        }
        WitchMode::SubOctave => {
            ui.horizontal_wrapped(|ui| {
                pui::draw_knob(ui, "Tone", &params.tone, setter, accent, KnobSize::medium());
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input_sine(i: usize) -> f32 {
        0.9 * (std::f32::consts::TAU * 220.0 * i as f32 / 48_000.0).sin()
    }

    /// A box running at 48 kHz with fresh states and snapped smoothers.
    fn box_at_48k() -> PitchWitch {
        PitchWitch {
            sample_rate: 48_000.0,
            channels: fresh_channels(48_000.0),
            ..PitchWitch::default()
        }
    }

    #[test]
    fn every_mode_output_stays_bounded() {
        for mode in WitchMode::all() {
            let mut witch = box_at_48k();
            for i in 0..48_000 {
                let out = witch.wet(mode, input_sine(i), i % 2);
                assert!(out.abs() <= 2.1, "{:?} output ran away: {out}", mode);
            }
        }
    }

    #[test]
    fn every_mode_produces_signal() {
        // Guards against a mis-wired dispatch arm passing the bound test
        // by simply outputting silence.
        for mode in WitchMode::all() {
            let mut witch = box_at_48k();
            let mut energy = 0.0f32;
            for i in 0..48_000 {
                let out = witch.wet(mode, input_sine(i), i % 2);
                energy += out * out;
            }
            let rms = (energy / 48_000.0f32).sqrt();
            assert!(rms > 1e-3, "{:?} came out silent (rms {rms})", mode);
        }
    }

    #[test]
    fn mode_switch_starts_from_silence() {
        // Run the Harmonize stage hard so both pitch voices are charged,
        // then simulate the mode switch (sync_mode is what process_one
        // calls when params.mode changes) and confirm the stage behaves
        // like a never-used box. The param layer is host-owned, so the
        // test drives the switch mechanism directly.
        let mut switched = box_at_48k();
        for i in 0..48_000 {
            // wet() routes through sync_mode the way process() does, so
            // last_mode lands on Harmonize (dispatch alone would leave it
            // at the default and the reset would never fire).
            let _ = switched.wet(WitchMode::Harmonize, input_sine(i), 0);
        }
        switched.sync_mode(WitchMode::SubOctave);
        let after_switch = switched.dispatch(WitchMode::Harmonize, 0.5, 0);

        let mut fresh = box_at_48k();
        let first = fresh.dispatch(WitchMode::Harmonize, 0.5, 0);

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
            let mut witch = box_at_48k();
            let mut prev = 0.0f32;
            let mut max_delta = 0.0f32;
            let mut min_fade = 1.0f32;
            let mut end_fade = 0.0f32;
            for i in 0..2_400 {
                let input = 0.5 * (std::f32::consts::TAU * 220.0 * i as f32 / 48_000.0).sin();
                let wet = witch.process_one(input, 0);
                let stomped = match stomp {
                    Some((a, b)) => i >= a && i < b,
                    None => false,
                };
                let fade = witch.fade_step(stomped);
                min_fade = min_fade.min(fade);
                let out = PitchWitch::mix(input, wet, fade);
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
        pedal_shared::param_audit::assert_params_are_honest(&PitchWitchParams::default());
    }
}
