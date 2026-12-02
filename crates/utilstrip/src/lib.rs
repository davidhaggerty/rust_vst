//! UtilityStrip — a 4-mode utility box. One `UtilMode` enum param picks
//! which stage chain runs; every mode is a verbatim copy of the source pedal,
//! whose crate has since been retired (see AGENTS.md, "Multifx boxes").
//!
//! Mode ↔ source pedal:
//! Mono ← monocore, Widen ← widemono, M/S ← sidewalk, Doubler ←
//! twintrack. (`tuneup` stays solo — the full-screen tuner has its own
//! latency semantics.)
//!
//! Mono, Widen, and M/S process the L/R pair in one call; Doubler runs
//! per channel with the stereo side argument.

use std::num::NonZeroU32;
use std::sync::Arc;

use nice_plug::prelude::*;
use pedal_shared::editor::{egui, pedal_editor, EditorState, PedalEguiEditor};
use pedal_shared::sync::{draw_sync_row, Subdivision, SyncParams};
use pedal_shared::ui::{self as pui, KnobSize};
use pedal_shared::{db_to_gain, lerp, safety_limit};

pub mod render;
mod stages;

const MAX_CHANNELS: usize = 2;

/// The four utility flavors in the box. The `#[id]`s freeze at first
/// release: they are what hosts store in automation lanes.
#[derive(Enum, Clone, Copy, PartialEq, Eq, Debug)]
pub enum UtilMode {
    #[id = "mono"]
    Mono,
    #[id = "widen"]
    Widen,
    #[id = "ms"]
    Ms,
    #[id = "doubler"]
    Doubler,
}

impl UtilMode {
    pub fn label(self) -> &'static str {
        match self {
            UtilMode::Mono => "Mono",
            UtilMode::Widen => "Widen",
            UtilMode::Ms => "M/S",
            UtilMode::Doubler => "Doubler",
        }
    }

    /// Picker order, headliner first. Enum order above is frozen because
    /// hosts store the variant index in automation, so only this list moves.
    pub fn all() -> [UtilMode; 4] {
        [UtilMode::Doubler, UtilMode::Widen, UtilMode::Ms, UtilMode::Mono]
    }

    /// Mono/Widen/M-S process the stereo pair in one call; Doubler runs
    /// per channel.
    fn is_stereo(self) -> bool {
        self != UtilMode::Doubler
    }

    /// The Width knob feeds the three stereo-shaping modes.
    fn uses_width(self) -> bool {
        self != UtilMode::Mono
    }

    /// The Center knob exists on Widen and M/S (Mono collapses through
    /// its own Fold extra instead).
    fn uses_center(self) -> bool {
        matches!(self, UtilMode::Widen | UtilMode::Ms)
    }

    /// Rate/Depth/Tone belong to the Doubler.
    fn uses_doubler(self) -> bool {
        self == UtilMode::Doubler
    }
}

pub struct UtilityStrip {
    params: Arc<UtilityStripParams>,
    sample_rate: f32,
    /// Project tempo reported by the host, if it reports one.
    tempo: Option<f32>,
    channels: [ChannelState; MAX_CHANNELS],
    /// Shared stereo state for the pair modes (the stages own little or
    /// no state, but the box keeps one slot per pair stage).
    haas: stages::haas::State,
    collapse: stages::collapse::State,
    ms: stages::ms::State,
    /// The mode the channel states were last reset for, so switching modes
    /// starts the new stage from silence instead of a stale buffer.
    last_mode: UtilMode,
    /// Bypass crossfade weight: 1.0 = fully wet, 0.0 = fully dry.
    bypass_fade: f32,
}

#[derive(Clone)]
struct ChannelState {
    doubler: stages::doubler::State,
    safety_env: f32,
}

impl ChannelState {
    /// Channel state at `sample_rate`; the Doubler ring holds a duration, so
    /// the rate has to reach the stage constructor.
    fn new(sample_rate: f32) -> Self {
        Self { doubler: stages::doubler::State::new(sample_rate), safety_env: 0.0 }
    }
}

impl Default for ChannelState {
    fn default() -> Self {
        Self::new(pedal_shared::TUNING_RATE)
    }
}

/// The smoothed knob values, read once per sample (or per frame for the
/// pair modes) so every stage sees the same values. Mix and Level live on
/// the params directly — only `wet()`/`process_stereo()` read them.
struct Knobs {
    width: f32,
    center: f32,
    fold: f32,
    rate: f32,
    depth: f32,
    tone: f32,
}

#[derive(Params)]
pub struct UtilityStripParams {
    #[id = "mode"]
    mode: EnumParam<UtilMode>,

    #[id = "bypass"]
    bypass: BoolParam,

    #[id = "width"]
    width: FloatParam,

    #[id = "center"]
    center: FloatParam,

    #[id = "mix"]
    mix: FloatParam,

    #[id = "level-db"]
    level_db: FloatParam,

    #[id = "fold"]
    fold: FloatParam,

    /// Sync toggle, note value, and fallback BPM for the modulation rate.
    #[nested]
    sync: SyncParams,

    #[id = "rate"]
    rate: FloatParam,

    #[id = "depth"]
    depth: FloatParam,

    #[id = "tone"]
    tone: FloatParam,

    #[persist = "editor-state"]
    editor_state: Arc<std::sync::RwLock<EditorState>>,
}

impl Default for UtilityStripParams {
    fn default() -> Self {
        let linear = |min, max| FloatRange::Linear { min, max };
        Self {
            // The Doubler is the reason this box exists — open on it, not on
            // the mono-collapse safety tool.
            mode: EnumParam::new("Mode", UtilMode::Doubler),
            bypass: BoolParam::new("Bypass", false),
            width: FloatParam::new("Width", stages::haas::DEFAULT_WIDTH, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            center: FloatParam::new("Center", stages::ms::DEFAULT_CENTER, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            mix: FloatParam::new("Mix", stages::doubler::DEFAULT_MIX, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            level_db: FloatParam::new("Level", 0.0, linear(-12.0, 12.0))
                .with_unit(" dB")
                .with_step_size(0.1)
                .with_smoother(SmoothingStyle::Linear(50.0))
                .with_value_to_string(formatters::v2s_f32_rounded(1)),
            fold: FloatParam::new("Fold", stages::collapse::DEFAULT_FOLD, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            sync: SyncParams::new(Subdivision::Eighth),
            rate: FloatParam::new("Rate", stages::doubler::DEFAULT_RATE_HZ, linear(0.05, 2.0))
                .with_unit(" Hz")
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            depth: FloatParam::new("Depth", stages::doubler::DEFAULT_DEPTH, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            tone: FloatParam::new("Tone", stages::doubler::DEFAULT_TONE, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            editor_state: Arc::new(std::sync::RwLock::new(EditorState::new(940, 612))),
        }
    }
}

/// Fresh channel states at `sample_rate` — the Doubler's ring is sized in
/// time, so the argument matters.
fn fresh_channels(sample_rate: f32) -> [ChannelState; MAX_CHANNELS] {
    core::array::from_fn(|_| ChannelState::new(sample_rate))
}

impl Default for UtilityStrip {
    fn default() -> Self {
        let sample_rate = 44_100.0;
        let strip = Self {
            params: Arc::new(UtilityStripParams::default()),
            sample_rate,
            tempo: None,
            channels: fresh_channels(sample_rate),
            haas: stages::haas::State::new(sample_rate),
            collapse: stages::collapse::State::default(),
            ms: stages::ms::State::default(),
            last_mode: UtilMode::Doubler,
            bypass_fade: 1.0,
        };
        strip.snap_smoothers();
        strip
    }
}

impl UtilityStrip {
    /// Snap every smoother to its default value. The host normally does
    /// this during `initialize()`; offline renders and unit tests have no
    /// host, and a smoother that never got its target sits at 0.0 forever
    /// (which silently turns the box into a dry passthrough).
    fn snap_smoothers(&self) {
        let params = &self.params;
        params.width.smoothed.reset(params.width.default_plain_value());
        params.center.smoothed.reset(params.center.default_plain_value());
        params.mix.smoothed.reset(params.mix.default_plain_value());
        params.level_db.smoothed.reset(params.level_db.default_plain_value());
        params.fold.smoothed.reset(params.fold.default_plain_value());
        params.rate.smoothed.reset(params.rate.default_plain_value());
        params.depth.smoothed.reset(params.depth.default_plain_value());
        params.tone.smoothed.reset(params.tone.default_plain_value());
    }

    fn read_knobs(&self) -> Knobs {
        let params = &self.params;
        Knobs {
            width: params.width.smoothed.next(),
            center: params.center.smoothed.next(),
            fold: params.fold.smoothed.next(),
            rate: params.sync.rate_hz(params.rate.smoothed.next(), self.tempo),
            depth: params.depth.smoothed.next(),
            tone: params.tone.smoothed.next(),
        }
    }

    /// Reset every stage's state when the selected mode changes, so the
    /// newly selected stage starts from silence.
    fn sync_mode(&mut self, mode: UtilMode) {
        if mode != self.last_mode {
            self.channels = fresh_channels(self.sample_rate);
            self.haas = stages::haas::State::new(self.sample_rate);
            self.collapse = stages::collapse::State::default();
            self.ms = stages::ms::State::default();
            self.last_mode = mode;
        }
    }

    /// The full stereo path for one frame of Mono, Widen, or M/S: state
    /// sync, pair-stage dispatch, dry/wet mix, level trim, safety per
    /// side. Bypass crossfade happens above this, in `process()`.
    fn process_stereo(&mut self, mode: UtilMode, l_in: f32, r_in: f32) -> (f32, f32) {
        self.sync_mode(mode);
        let k = self.read_knobs();
        let mix = self.params.mix.smoothed.next();
        let level = db_to_gain(self.params.level_db.smoothed.next());

        let (l_wet, r_wet) = match mode {
            UtilMode::Mono => stages::collapse::process(
                l_in,
                r_in,
                &mut self.collapse,
                &stages::collapse::Params { fold: k.fold },
            ),
            UtilMode::Widen => {
                // WideMono sums to mono first, then Haas-widens the pair.
                let mono = (l_in + r_in) * 0.5;
                stages::haas::process(
                    mono,
                    &mut self.haas,
                    &stages::haas::Params { width: k.width, center: k.center },
                    self.sample_rate,
                )
            }
            UtilMode::Ms => stages::ms::process(
                l_in,
                r_in,
                &mut self.ms,
                &stages::ms::Params { width: k.width, center: k.center },
            ),
            // Doubler runs per channel instead.
            _ => (l_in, r_in),
        };

        let l = lerp(l_in, l_wet, mix) * level;
        let r = lerp(r_in, r_wet, mix) * level;
        let [left, right] = &mut self.channels;
        (
            safety_limit(l, &mut left.safety_env, 1.0, 0.9975),
            safety_limit(r, &mut right.safety_env, 1.0, 0.9975),
        )
    }

    /// Run one sample through the Doubler (the only per-channel mode).
    fn dispatch_doubler(&mut self, input: f32, channel_idx: usize) -> f32 {
        let k = self.read_knobs();
        let side = if channel_idx == 0 { -1.0 } else { 1.0 };
        let channel = &mut self.channels[channel_idx];
        stages::doubler::process(
            input,
            &mut channel.doubler,
            side,
            &stages::doubler::Params {
                rate_hz: k.rate,
                depth: k.depth,
                width: k.width * std::f32::consts::PI,
                tone: k.tone,
            },
            self.sample_rate,
        )
    }

    /// The full mono effect path for the Doubler: state sync, stage
    /// dispatch, dry/wet mix, level trim, safety limit. Bypass crossfade
    /// happens above this, in `process()`.
    fn wet(&mut self, mode: UtilMode, input: f32, channel_idx: usize) -> f32 {
        self.sync_mode(mode);

        let mix = self.params.mix.smoothed.next();
        let level_db = self.params.level_db.smoothed.next();

        let out = self.dispatch_doubler(input, channel_idx);
        let channel = &mut self.channels[channel_idx];
        let mixed = lerp(input, out, mix);
        safety_limit(mixed * db_to_gain(level_db), &mut channel.safety_env, 1.0, 0.9975)
    }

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

impl Plugin for UtilityStrip {
    const NAME: &'static str = "UtilityStrip";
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
        self.channels = fresh_channels(self.sample_rate);
        self.haas = stages::haas::State::new(self.sample_rate);
        self.collapse = stages::collapse::State::default();
        self.ms = stages::ms::State::default();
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

        if mode.is_stereo() {
            let channels = buffer.as_slice();
            if channels.len() >= 2 {
                let n = channels[0].len().min(channels[1].len());
                let (rows_l, rows_r) = channels.split_at_mut(1);
                for (l_s, r_s) in rows_l[0].iter_mut().zip(rows_r[0].iter_mut()).take(n) {
                    let l_in = pedal_shared::finite_audio(*l_s);
                    let r_in = pedal_shared::finite_audio(*r_s);
                    let (l_wet, r_wet) = self.process_stereo(mode, l_in, r_in);
                    let fade = self.fade_step(bypassed);
                    *l_s = Self::mix(l_in, l_wet, fade);
                    *r_s = Self::mix(r_in, r_wet, fade);
                }
            }
            return ProcessStatus::Normal;
        }

        for (channel_idx, channel) in buffer.as_slice().iter_mut().enumerate().take(MAX_CHANNELS) {
            for sample in channel.iter_mut() {
                let input = pedal_shared::finite_audio(*sample);
                let wet = self.process_one(input, channel_idx);
                let fade = self.fade_step(bypassed);
                *sample = Self::mix(input, wet, fade);
            }
        }
        ProcessStatus::Normal
    }
}

/// Draw UtilityStrip's editor into `ui`.
///
/// The single copy of the drawing code: `Plugin::editor` wraps this in
/// the host's editor closure, and `ui_shots` paints it offscreen through
/// the same function, so a screenshot cannot drift from what the plugin
/// actually draws.
pub fn draw_ui(ui: &mut egui::Ui, setter: &ParamSetter, params: &UtilityStripParams) {
    pui::Palette::mono().apply(ui.ctx());
    let accent = egui::Color32::from_rgb(190, 170, 220);
    let background = egui::Color32::from_rgb(16, 15, 22);
    let band = egui::Color32::from_rgb(28, 26, 40);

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

            pui::Scenery::canyon(accent).paint(ui, rect);
            let mode = params.mode.value();
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.heading(egui::RichText::new("UTILITY STRIP").color(accent).size(26.0));
                    ui.label(
                        egui::RichText::new("4-Mode Utility Station")
                            .size(12.0)
                            .color(egui::Color32::from_rgb(222, 216, 238)),
                    );
                });
                let preview = if mode.uses_width() {
                    pui::Preview::Width(params.width.value())
                } else {
                    pui::Preview::Mix(params.mix.value())
                };
                pui::draw_header_controls(ui, setter, &params.bypass, preview, accent);
            });
            ui.add_space(6.0);

            pui::draw_mode_tabs(ui, setter, &params.mode, UtilMode::all(), UtilMode::label, accent);
            ui.add_space(8.0);

            ui.columns(2, |cols| {
                pui::draw_group(&mut cols[0], "STEREO", accent, |ui| {
                    ui.horizontal(|ui| {
                        ui.add_enabled_ui(mode.uses_width(), |ui| {
                            pui::draw_knob(
                                ui,
                                "Width",
                                &params.width,
                                setter,
                                accent,
                                KnobSize::large(),
                            );
                        });
                        ui.add_enabled_ui(mode.uses_center(), |ui| {
                            pui::draw_knob(
                                ui,
                                "Center",
                                &params.center,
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
                        ui.add_enabled_ui(mode == UtilMode::Mono, |ui| {
                            pui::draw_knob(
                                ui,
                                "Fold",
                                &params.fold,
                                setter,
                                accent,
                                KnobSize::medium(),
                            );
                        });
                        ui.add_enabled_ui(mode.uses_doubler(), |ui| {
                            pui::draw_knob(
                                ui,
                                "Rate",
                                &params.rate,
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

impl ClapPlugin for UtilityStrip {
    const CLAP_ID: &'static str = "com.dhaggerty.utilitystrip";
    const CLAP_DESCRIPTION: Option<&'static str> =
        Some("UtilityStrip: a 4-mode utility multi-effect box");
    const CLAP_MANUAL_URL: Option<&'static str> = None;
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] =
        &[ClapFeature::AudioEffect, ClapFeature::Stereo, ClapFeature::Utility];
}

impl Vst3Plugin for UtilityStrip {
    const VST3_CLASS_ID: [u8; 16] = *b"DhagUtilStrip100";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] =
        &[Vst3SubCategory::Fx, Vst3SubCategory::Spatial];
}

nice_export_clap!(UtilityStrip);
nice_export_vst3!(UtilityStrip);

// ---------------------------------------------------------------------------
// UI helpers
// ---------------------------------------------------------------------------

/// The active mode's extra controls. Only the knobs the selected stage
/// actually reads are shown; the params themselves always exist so their
/// IDs stay frozen.
fn draw_extras(
    ui: &mut egui::Ui,
    setter: &ParamSetter,
    params: &UtilityStripParams,
    mode: UtilMode,
    accent: egui::Color32,
) {
    match mode {
        UtilMode::Mono => {
            ui.label(
                egui::RichText::new(
                    "Fold collapses the pair toward mono; Width/Center belong to the stereo modes",
                )
                .size(11.0)
                .color(egui::Color32::from_rgb(115, 105, 145)),
            );
        }
        UtilMode::Widen | UtilMode::Ms => {
            ui.label(
                egui::RichText::new("Width spreads the sides, Center keeps the middle intact")
                    .size(11.0)
                    .color(egui::Color32::from_rgb(115, 105, 145)),
            );
        }
        UtilMode::Doubler => {
            ui.horizontal_wrapped(|ui| {
                pui::draw_knob(ui, "Depth", &params.depth, setter, accent, KnobSize::medium());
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
    fn box_at_48k() -> UtilityStrip {
        UtilityStrip {
            sample_rate: 48_000.0,
            channels: fresh_channels(48_000.0),
            ..UtilityStrip::default()
        }
    }

    /// Run the signal through one mode, choosing the mono or stereo path
    /// the way `process()` would; returns the left/mono output.
    fn run_mode(strip: &mut UtilityStrip, mode: UtilMode, input: f32) -> f32 {
        if mode.is_stereo() {
            let (l, _) = strip.process_stereo(mode, input, input);
            l
        } else {
            strip.wet(mode, input, 0)
        }
    }

    #[test]
    fn every_mode_output_stays_bounded() {
        for mode in UtilMode::all() {
            let mut strip = box_at_48k();
            for i in 0..48_000 {
                let out = run_mode(&mut strip, mode, input_sine(i));
                assert!(out.abs() <= 2.1, "{:?} output ran away: {out}", mode);
            }
        }
    }

    #[test]
    fn every_mode_produces_signal() {
        // Guards against a mis-wired dispatch arm passing the bound test
        // by simply outputting silence.
        for mode in UtilMode::all() {
            let mut strip = box_at_48k();
            let mut energy = 0.0f32;
            for i in 0..48_000 {
                let out = run_mode(&mut strip, mode, input_sine(i));
                energy += out * out;
            }
            let rms = (energy / 48_000.0f32).sqrt();
            assert!(rms > 1e-3, "{:?} came out silent (rms {rms})", mode);
        }
    }

    #[test]
    fn mode_switch_starts_from_silence() {
        // Drive the Doubler through wet() (the path process() uses, so
        // last_mode lands on it), switch away so the reset fires, then
        // assert the Doubler matches a never-used box.
        let mut switched = box_at_48k();
        for i in 0..48_000 {
            let _ = switched.wet(UtilMode::Doubler, input_sine(i), 0);
        }
        switched.sync_mode(UtilMode::Mono);
        let after_switch = switched.dispatch_doubler(0.5, 0);

        let mut fresh = box_at_48k();
        let first = fresh.dispatch_doubler(0.5, 0);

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
            let mut strip = box_at_48k();
            let mut prev = 0.0f32;
            let mut max_delta = 0.0f32;
            let mut min_fade = 1.0f32;
            let mut end_fade = 0.0f32;
            for i in 0..2_400 {
                let input = 0.5 * (std::f32::consts::TAU * 220.0 * i as f32 / 48_000.0).sin();
                let wet = strip.process_one(input, 0);
                let stomped = match stomp {
                    Some((a, b)) => i >= a && i < b,
                    None => false,
                };
                let fade = strip.fade_step(stomped);
                min_fade = min_fade.min(fade);
                let out = UtilityStrip::mix(input, wet, fade);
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
        pedal_shared::param_audit::assert_params_are_honest(&UtilityStripParams::default());
    }
}
