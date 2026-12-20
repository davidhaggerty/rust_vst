//! HallPass — a 5-mode reverb box. One `HallMode` enum param picks which
//! stage chain runs; every mode is a verbatim copy of the source pedal,
//! whose crate has since been retired (see AGENTS.md, "Multifx boxes").
//!
//! Mode ↔ source pedal:
//! Hall ← spacereign, Spring ← coilreverb, Plate ← goldplate, Gated ←
//! gateverb, Swell ← swellverb.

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

const MAX_CHANNELS: usize = 2;

/// The five reverb flavors in the box. The `#[id]`s freeze at first
/// release: they are what hosts store in automation lanes.
#[derive(Enum, Clone, Copy, PartialEq, Eq, Debug)]
pub enum HallMode {
    #[id = "hall"]
    Hall,
    #[id = "spring"]
    Spring,
    #[id = "plate"]
    Plate,
    #[id = "gated"]
    Gated,
    #[id = "swell"]
    Swell,
}

impl HallMode {
    pub fn label(self) -> &'static str {
        match self {
            HallMode::Hall => "Hall",
            HallMode::Spring => "Spring",
            HallMode::Plate => "Plate",
            HallMode::Gated => "Gated",
            HallMode::Swell => "Swell",
        }
    }

    pub fn all() -> [HallMode; 5] {
        [HallMode::Hall, HallMode::Spring, HallMode::Plate, HallMode::Gated, HallMode::Swell]
    }

    /// The Damp knob feeds the algorithmic stages; Gated and Swell have
    /// no damping control.
    fn uses_damp(self) -> bool {
        matches!(self, HallMode::Hall | HallMode::Spring | HallMode::Plate)
    }

    /// Pre-delay exists on Hall and Plate only.
    fn uses_pre_delay(self) -> bool {
        matches!(self, HallMode::Hall | HallMode::Plate)
    }
}

pub struct HallPass {
    params: Arc<HallPassParams>,
    sample_rate: f32,
    /// Project tempo reported by the host, if it reports one.
    tempo: Option<f32>,
    channels: [ChannelState; MAX_CHANNELS],
    /// The mode the channel states were last reset for, so switching modes
    /// starts the new stage from silence instead of a stale tail.
    last_mode: HallMode,
    /// Bypass crossfade weight: 1.0 = fully wet, 0.0 = fully dry.
    bypass_fade: f32,
    transition: pedal_shared::ModeTransition,
}

#[derive(Clone)]
struct ChannelState {
    reverb: stages::reverb::State,
    spring: stages::spring::State,
    plate: stages::plate::State,
    gverb: stages::gverb::State,
    swellv: stages::swellv::State,
    safety_env: f32,
}

impl ChannelState {
    /// Channel state for `channel` (0 = left, 1 = right) at `sample_rate`.
    ///
    /// The reverb tanks size their delay lines from the rate, so this is where
    /// a 96 kHz host gets a proportionally larger tank instead of a tank whose
    /// reflections all arrive at double speed.
    fn new(sample_rate: f32, channel: usize) -> Self {
        let side = if channel == 0 { -1.0 } else { 1.0 };
        Self {
            reverb: stages::reverb::State::new(sample_rate, side),
            spring: stages::spring::State::new(sample_rate),
            plate: stages::plate::State::new(sample_rate),
            gverb: stages::gverb::State::new(sample_rate),
            swellv: stages::swellv::State::new(sample_rate),
            safety_env: 0.0,
        }
    }
}

impl Default for ChannelState {
    fn default() -> Self {
        Self::new(pedal_shared::TUNING_RATE, 0)
    }
}

/// The smoothed knob values, read once per sample so every stage sees the
/// same values. (Mix and Level live on the params directly — only `wet()`
/// reads them, next to where they are applied.)
struct Knobs {
    decay: f32,
    damp: f32,
    size: f32,
    pre_delay: f32,
    shimmer: f32,
    width: f32,
    wobble: f32,
    drive: f32,
    mod_amt: f32,
    hold: f32,
    release: f32,
    swell: f32,
}

#[derive(Params)]
pub struct HallPassParams {
    #[id = "mode"]
    mode: EnumParam<HallMode>,

    #[id = "bypass"]
    bypass: BoolParam,

    #[id = "decay"]
    decay: FloatParam,

    #[id = "damp"]
    damp: FloatParam,

    #[id = "mix"]
    mix: FloatParam,

    #[id = "level-db"]
    level_db: FloatParam,

    #[id = "size"]
    size: FloatParam,

    /// Sync toggle, note value, and fallback BPM for the pre-delay.
    #[nested]
    sync: SyncParams,

    #[id = "pre-delay"]
    pre_delay: FloatParam,

    #[id = "shimmer"]
    shimmer: FloatParam,

    #[id = "width"]
    width: FloatParam,

    #[id = "wobble"]
    wobble: FloatParam,

    #[id = "drive"]
    drive: FloatParam,

    #[id = "mod-amt"]
    mod_amt: FloatParam,

    #[id = "hold"]
    hold: FloatParam,

    #[id = "release"]
    release: FloatParam,

    #[id = "swell"]
    swell: FloatParam,

    #[persist = "editor-state"]
    editor_state: Arc<std::sync::RwLock<EditorState>>,
}

impl Default for HallPassParams {
    fn default() -> Self {
        let linear = |min, max| FloatRange::Linear { min, max };
        Self {
            mode: EnumParam::new("Mode", HallMode::Hall),
            bypass: BoolParam::new("Bypass", false),
            decay: FloatParam::new("Decay", stages::spring::DEFAULT_DECAY, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            damp: FloatParam::new("Damp", stages::spring::DEFAULT_DAMP, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            mix: FloatParam::new("Mix", stages::reverb::DEFAULT_MIX, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            level_db: FloatParam::new("Level", 0.0, linear(-12.0, 12.0))
                .with_unit(" dB")
                .with_step_size(0.1)
                .with_smoother(SmoothingStyle::Linear(50.0))
                .with_value_to_string(formatters::v2s_f32_rounded(1)),
            size: FloatParam::new("Size", stages::reverb::DEFAULT_SIZE, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            sync: SyncParams::new(Subdivision::Sixteenth),
            pre_delay: FloatParam::new(
                "Pre-Delay",
                stages::reverb::DEFAULT_PREDELAY_MS,
                linear(0.0, 120.0),
            )
            .with_unit(" ms")
            .with_step_size(0.5)
            .with_smoother(SmoothingStyle::Linear(30.0)),
            shimmer: FloatParam::new("Shimmer", stages::reverb::DEFAULT_SHIMMER, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            width: FloatParam::new("Width", stages::reverb::DEFAULT_WIDTH, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            wobble: FloatParam::new("Wobble", stages::spring::DEFAULT_WOBBLE, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            drive: FloatParam::new("Drive", stages::spring::DEFAULT_DRIVE, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            mod_amt: FloatParam::new("Mod", stages::plate::DEFAULT_MOD, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            hold: FloatParam::new("Hold", stages::gverb::DEFAULT_HOLD_MS, linear(10.0, 500.0))
                .with_unit(" ms")
                .with_step_size(1.0)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            release: FloatParam::new(
                "Release",
                stages::gverb::DEFAULT_RELEASE_MS,
                linear(5.0, 200.0),
            )
            .with_unit(" ms")
            .with_step_size(1.0)
            .with_smoother(SmoothingStyle::Linear(30.0)),
            swell: FloatParam::new("Swell", stages::swellv::DEFAULT_SWELL, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0))
                .with_value_to_string(units::secs_display(stages::swellv::swell_to_sec)),
            editor_state: Arc::new(std::sync::RwLock::new(EditorState::new(940, 692))),
        }
    }
}

/// Fresh channel states at `sample_rate`.
fn fresh_channels(sample_rate: f32) -> [ChannelState; MAX_CHANNELS] {
    core::array::from_fn(|channel| ChannelState::new(sample_rate, channel))
}

impl Default for HallPass {
    fn default() -> Self {
        let sample_rate = 44_100.0;
        let hall = Self {
            params: Arc::new(HallPassParams::default()),
            sample_rate,
            tempo: None,
            channels: fresh_channels(sample_rate),
            last_mode: HallMode::Hall,
            bypass_fade: 1.0,
            transition: Default::default(),
        };
        hall.snap_smoothers();
        hall
    }
}

impl HallPass {
    /// Snap every smoother to its default value. The host normally does
    /// this during `initialize()`; offline renders and unit tests have no
    /// host, and a smoother that never got its target sits at 0.0 forever
    /// (which silently turns the box into a dry passthrough).
    fn snap_smoothers(&self) {
        let params = &self.params;
        params.decay.smoothed.reset(params.decay.default_plain_value());
        params.damp.smoothed.reset(params.damp.default_plain_value());
        params.mix.smoothed.reset(params.mix.default_plain_value());
        params.level_db.smoothed.reset(params.level_db.default_plain_value());
        params.size.smoothed.reset(params.size.default_plain_value());
        params.pre_delay.smoothed.reset(params.pre_delay.default_plain_value());
        params.shimmer.smoothed.reset(params.shimmer.default_plain_value());
        params.width.smoothed.reset(params.width.default_plain_value());
        params.wobble.smoothed.reset(params.wobble.default_plain_value());
        params.drive.smoothed.reset(params.drive.default_plain_value());
        params.mod_amt.smoothed.reset(params.mod_amt.default_plain_value());
        params.hold.smoothed.reset(params.hold.default_plain_value());
        params.release.smoothed.reset(params.release.default_plain_value());
        params.swell.smoothed.reset(params.swell.default_plain_value());
    }

    fn read_knobs(&self) -> Knobs {
        let params = &self.params;
        Knobs {
            decay: params.decay.smoothed.next(),
            damp: params.damp.smoothed.next(),
            size: params.size.smoothed.next(),
            pre_delay: params.sync.time_ms(params.pre_delay.smoothed.next(), self.tempo),
            shimmer: params.shimmer.smoothed.next(),
            width: params.width.smoothed.next(),
            wobble: params.wobble.smoothed.next(),
            drive: params.drive.smoothed.next(),
            mod_amt: params.mod_amt.smoothed.next(),
            hold: params.hold.smoothed.next(),
            release: params.release.smoothed.next(),
            swell: params.swell.smoothed.next(),
        }
    }

    /// Reset every stage's state when the selected mode changes, so the
    /// newly selected stage starts from silence instead of a stale tail.
    fn sync_mode(&mut self, mode: HallMode) {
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
    fn dispatch(&mut self, mode: HallMode, input: f32, channel_idx: usize) -> f32 {
        self.dispatch_channel(mode, input, channel_idx, &self.read_knobs())
    }

    fn dispatch_channel(
        &mut self,
        mode: HallMode,
        input: f32,
        channel_idx: usize,
        k: &Knobs,
    ) -> f32 {
        let sample_rate = self.sample_rate;
        let channel = &mut self.channels[channel_idx];

        match mode {
            HallMode::Hall => {
                // SpaceReign's stage owns the dry/wet mix and takes the
                // stereo side (-1 left, +1 right); width is scaled to
                // radians the way its lib does.
                let side = if channel_idx == 0 { -1.0 } else { 1.0 };
                stages::reverb::process(
                    input,
                    &mut channel.reverb,
                    side,
                    &stages::reverb::Params {
                        size: k.size,
                        decay: k.decay,
                        damp: k.damp,
                        pre_delay_ms: k.pre_delay,
                        mix: 1.0,
                        width: k.width * std::f32::consts::PI,
                        shimmer: k.shimmer,
                    },
                    sample_rate,
                )
            }
            HallMode::Spring => stages::spring::process(
                input,
                &mut channel.spring,
                &stages::spring::Params {
                    decay: k.decay,
                    damp: k.damp,
                    wobble: k.wobble,
                    drive: k.drive,
                },
                sample_rate,
            ),
            HallMode::Plate => stages::plate::process(
                input,
                &mut channel.plate,
                &stages::plate::Params {
                    decay: k.decay,
                    damp: k.damp,
                    // GoldPlate's own pre-delay range stops at 100 ms.
                    pre_delay_ms: k.pre_delay.min(100.0),
                    mod_amt: k.mod_amt,
                },
                sample_rate,
            ),
            HallMode::Gated => stages::gverb::process(
                input,
                &mut channel.gverb,
                &stages::gverb::Params { decay: k.decay, hold_ms: k.hold, release_ms: k.release },
                sample_rate,
            ),
            HallMode::Swell => stages::swellv::process(
                input,
                &mut channel.swellv,
                &stages::swellv::Params { decay: k.decay, swell: k.swell },
                sample_rate,
            ),
        }
    }

    /// The full effect path for one sample: state sync, stage dispatch,
    /// dry/wet mix, level trim, safety limit. Bypass crossfade happens
    /// above this, in `process()`.
    fn wet(&mut self, mode: HallMode, input: f32, channel_idx: usize) -> f32 {
        self.begin_frame(mode)(input, channel_idx)
    }

    /// Advance shared smoothers once, then apply the same settings to both channels.
    fn begin_frame(&mut self, mode: HallMode) -> impl FnMut(f32, usize) -> f32 + '_ {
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

impl Plugin for HallPass {
    const NAME: &'static str = "HallPass";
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

/// Draw HallPass's editor into `ui`.
///
/// The single copy of the drawing code: `Plugin::editor` wraps this in
/// the host's editor closure, and `ui_shots` paints it offscreen through
/// the same function, so a screenshot cannot drift from what the plugin
/// actually draws.
pub fn draw_ui(ui: &mut egui::Ui, setter: &ParamSetter, params: &HallPassParams) {
    pui::Palette::cathedral().apply(ui.ctx());
    let accent = egui::Color32::from_rgb(255, 200, 120);
    let background = egui::Color32::from_rgb(18, 14, 34);
    let band = egui::Color32::from_rgb(30, 22, 54);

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

            pui::Scenery::neon_rift(accent).paint(ui, rect);
            let mode = params.mode.value();
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.heading(egui::RichText::new("HALL PASS").color(accent).size(26.0));
                    ui.label(
                        egui::RichText::new("5-Mode Reverb Station")
                            .size(12.0)
                            .color(egui::Color32::from_rgb(238, 231, 220)),
                    );
                });
                let preview = pui::Preview::Mix(params.mix.value());
                pui::draw_header_controls(ui, setter, &params.bypass, preview, accent);
            });
            ui.add_space(6.0);

            pui::draw_mode_tabs(ui, setter, &params.mode, HallMode::all(), HallMode::label, accent);
            ui.add_space(8.0);

            ui.columns(2, |cols| {
                pui::draw_group(&mut cols[0], "SPACE", accent, |ui| {
                    ui.horizontal(|ui| {
                        pui::draw_knob(
                            ui,
                            "Decay",
                            &params.decay,
                            setter,
                            accent,
                            KnobSize::large(),
                        );
                        ui.add_enabled_ui(mode.uses_damp(), |ui| {
                            pui::draw_knob(
                                ui,
                                "Damp",
                                &params.damp,
                                setter,
                                accent,
                                KnobSize::medium(),
                            );
                        });
                    });
                    ui.add_space(4.0);
                    draw_sync_row(ui, setter, &params.sync, accent);
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.add_enabled_ui(mode.uses_pre_delay(), |ui| {
                            pui::draw_knob(
                                ui,
                                "Pre-Delay",
                                &params.pre_delay,
                                setter,
                                accent,
                                KnobSize::medium(),
                            );
                        });
                        pui::draw_knob(ui, "Mix", &params.mix, setter, accent, KnobSize::medium());
                    });
                });

                pui::draw_group(&mut cols[1], "OUTPUT", accent, |ui| {
                    ui.horizontal(|ui| {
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

impl ClapPlugin for HallPass {
    const CLAP_ID: &'static str = "com.dhaggerty.hallpass";
    const CLAP_DESCRIPTION: Option<&'static str> =
        Some("HallPass: a 5-mode reverb multi-effect box");
    const CLAP_MANUAL_URL: Option<&'static str> = None;
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] =
        &[ClapFeature::AudioEffect, ClapFeature::Stereo, ClapFeature::Reverb];
}

impl Vst3Plugin for HallPass {
    const VST3_CLASS_ID: [u8; 16] = *b"DhagHallPass1000";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] =
        &[Vst3SubCategory::Fx, Vst3SubCategory::Reverb];
}

nice_export_clap!(HallPass);
nice_export_vst3!(HallPass);

// ---------------------------------------------------------------------------
// UI helpers
// ---------------------------------------------------------------------------

/// The active mode's extra controls. Only the knobs the selected stage
/// actually reads are shown; the params themselves always exist so their
/// IDs stay frozen.
fn draw_extras(
    ui: &mut egui::Ui,
    setter: &ParamSetter,
    params: &HallPassParams,
    mode: HallMode,
    accent: egui::Color32,
) {
    ui.horizontal_wrapped(|ui| match mode {
        HallMode::Hall => {
            pui::draw_knob(ui, "Size", &params.size, setter, accent, KnobSize::medium());
            pui::draw_knob(ui, "Shimmer", &params.shimmer, setter, accent, KnobSize::medium());
            pui::draw_knob(ui, "Width", &params.width, setter, accent, KnobSize::medium());
        }
        HallMode::Spring => {
            pui::draw_knob(ui, "Wobble", &params.wobble, setter, accent, KnobSize::medium());
            pui::draw_knob(ui, "Drive", &params.drive, setter, accent, KnobSize::medium());
        }
        HallMode::Plate => {
            pui::draw_knob(ui, "Mod", &params.mod_amt, setter, accent, KnobSize::medium());
        }
        HallMode::Gated => {
            pui::draw_knob(ui, "Hold", &params.hold, setter, accent, KnobSize::medium());
            pui::draw_knob(ui, "Release", &params.release, setter, accent, KnobSize::medium());
        }
        HallMode::Swell => {
            pui::draw_knob(ui, "Swell", &params.swell, setter, accent, KnobSize::medium());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input_sine(i: usize) -> f32 {
        0.9 * (std::f32::consts::TAU * 220.0 * i as f32 / 48_000.0).sin()
    }

    /// A box running at 48 kHz with fresh states and snapped smoothers.
    fn box_at_48k() -> HallPass {
        HallPass {
            sample_rate: 48_000.0,
            channels: fresh_channels(48_000.0),
            ..HallPass::default()
        }
    }

    #[test]
    fn every_mode_output_stays_bounded() {
        for mode in HallMode::all() {
            let mut hall = box_at_48k();
            for i in 0..48_000 {
                let out = hall.wet(mode, input_sine(i), i % 2);
                assert!(out.abs() <= 2.1, "{:?} output ran away: {out}", mode);
            }
        }
    }

    #[test]
    fn every_mode_produces_signal() {
        // Guards against a mis-wired dispatch arm passing the bound test
        // by simply outputting silence.
        for mode in HallMode::all() {
            let mut hall = box_at_48k();
            let mut energy = 0.0f32;
            for i in 0..48_000 {
                let out = hall.wet(mode, input_sine(i), i % 2);
                energy += out * out;
            }
            let rms = (energy / 48_000.0f32).sqrt();
            assert!(rms > 1e-3, "{:?} came out silent (rms {rms})", mode);
        }
    }

    #[test]
    fn mode_switch_starts_from_silence() {
        // Run the Plate stage hard so its tail is ringing, then simulate
        // the mode switch (sync_mode is what process_one calls when
        // params.mode changes) and confirm the stage behaves like a
        // never-used box. The param layer is host-owned, so the test
        // drives the switch mechanism directly.
        let mut switched = box_at_48k();
        for i in 0..48_000 {
            // wet() routes through sync_mode the way process() does, so
            // last_mode lands on Plate (dispatch alone would leave it at
            // the default and the reset would never fire).
            let _ = switched.wet(HallMode::Plate, input_sine(i), 0);
        }
        switched.sync_mode(HallMode::Spring);
        let after_switch = switched.dispatch(HallMode::Plate, 0.5, 0);

        let mut fresh = box_at_48k();
        let first = fresh.dispatch(HallMode::Plate, 0.5, 0);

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
            let mut hall = box_at_48k();
            let mut prev = 0.0f32;
            let mut max_delta = 0.0f32;
            let mut min_fade = 1.0f32;
            let mut end_fade = 0.0f32;
            for i in 0..2_400 {
                let input = 0.5 * (std::f32::consts::TAU * 220.0 * i as f32 / 48_000.0).sin();
                let wet = hall.process_one(input, 0);
                let stomped = match stomp {
                    Some((a, b)) => i >= a && i < b,
                    None => false,
                };
                let fade = hall.fade_step(stomped);
                min_fade = min_fade.min(fade);
                let out = HallPass::mix(input, wet, fade);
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
        pedal_shared::param_audit::assert_params_are_honest(&HallPassParams::default());
    }
}
