//! DynamicsDesk — a 5-mode dynamics box. One `DeskMode` enum param picks
//! which stage chain runs; every mode is a verbatim copy of the source pedal,
//! whose crate has since been retired (see AGENTS.md, "Multifx boxes").
//!
//! Mode ↔ source pedal:
//! Comp ← squeezebox, Opto ← optoglow, Limiter ← brickwall,
//! Gate ← cutwire, Swell ← ebbtide.
//!
//! SqueezeBox and OptoGlow also report gain reduction for their needle
//! meters; the box drops that second tuple element (no meter yet) and
//! keeps only the audio.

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

/// The five dynamics flavors in the box. The `#[id]`s freeze at first
/// release: they are what hosts store in automation lanes.
#[derive(Enum, Clone, Copy, PartialEq, Eq, Debug)]
pub enum DeskMode {
    #[id = "comp"]
    Comp,
    #[id = "opto"]
    Opto,
    #[id = "limiter"]
    Limiter,
    #[id = "gate"]
    Gate,
    #[id = "swell"]
    Swell,
}

impl DeskMode {
    pub fn label(self) -> &'static str {
        match self {
            DeskMode::Comp => "Comp",
            DeskMode::Opto => "Opto",
            DeskMode::Limiter => "Limiter",
            DeskMode::Gate => "Gate",
            DeskMode::Swell => "Swell",
        }
    }

    pub fn all() -> [DeskMode; 5] {
        [DeskMode::Comp, DeskMode::Opto, DeskMode::Limiter, DeskMode::Gate, DeskMode::Swell]
    }

    /// The Threshold knob feeds the modes whose source has one (Opto's
    /// program-dependent level and the Limiter's ceiling do not).
    fn uses_threshold(self) -> bool {
        matches!(self, DeskMode::Comp | DeskMode::Gate | DeskMode::Swell)
    }

    /// Attack exists on the studio comp and the swell.
    fn uses_attack(self) -> bool {
        matches!(self, DeskMode::Comp | DeskMode::Swell)
    }

    /// Release exists everywhere except Opto (its times come from the
    /// mode switch).
    fn uses_release(self) -> bool {
        self != DeskMode::Opto
    }

    /// Makeup gain exists on the three upward-acting stages.
    fn uses_makeup(self) -> bool {
        matches!(self, DeskMode::Comp | DeskMode::Opto | DeskMode::Limiter)
    }
}

pub struct DynamicsDesk {
    params: Arc<DynamicsDeskParams>,
    sample_rate: f32,
    channels: [ChannelState; MAX_CHANNELS],
    /// The mode the channel states were last reset for, so switching modes
    /// starts the new stage from silence instead of a stale envelope.
    last_mode: DeskMode,
    /// Bypass crossfade weight: 1.0 = fully wet, 0.0 = fully dry.
    bypass_fade: f32,
    transition: pedal_shared::ModeTransition,
}

#[derive(Clone)]
struct ChannelState {
    compress: stages::compress::State,
    opto: stages::opto::State,
    limiter: stages::limiter::State,
    gate: stages::gate::State,
    swell: stages::swell::State,
    safety_env: f32,
}

impl Default for ChannelState {
    fn default() -> Self {
        Self {
            compress: stages::compress::State::default(),
            opto: stages::opto::State::default(),
            limiter: stages::limiter::State::default(),
            gate: stages::gate::State::default(),
            swell: stages::swell::State::default(),
            safety_env: 0.0,
        }
    }
}

/// The smoothed knob values, read once per sample so every stage sees the
/// same values. Mix and Level live on the params directly — only `wet()`
/// reads them, next to where they are applied.
struct Knobs {
    threshold: f32,
    attack: f32,
    release: f32,
    makeup: f32,
    ratio: f32,
    knee: f32,
    ceiling: f32,
    peak: f32,
    range: f32,
    depth: f32,
}

#[derive(Params)]
pub struct DynamicsDeskParams {
    #[id = "mode"]
    mode: EnumParam<DeskMode>,

    #[id = "bypass"]
    bypass: BoolParam,

    #[id = "threshold"]
    threshold: FloatParam,

    #[id = "attack"]
    attack: FloatParam,

    #[id = "release"]
    release: FloatParam,

    #[id = "mix"]
    mix: FloatParam,

    #[id = "level-db"]
    level_db: FloatParam,

    #[id = "makeup-db"]
    makeup_db: FloatParam,

    #[id = "ratio"]
    ratio: FloatParam,

    #[id = "knee"]
    knee: FloatParam,

    #[id = "ceiling-db"]
    ceiling_db: FloatParam,

    #[id = "peak"]
    peak: FloatParam,

    #[id = "opto-mode"]
    opto_mode: EnumParam<stages::opto::OptoMode>,

    #[id = "range"]
    range: FloatParam,

    #[id = "depth"]
    depth: FloatParam,

    #[persist = "editor-state"]
    editor_state: Arc<std::sync::RwLock<EditorState>>,
}

impl Default for DynamicsDeskParams {
    fn default() -> Self {
        let linear = |min, max| FloatRange::Linear { min, max };
        Self {
            mode: EnumParam::new("Mode", DeskMode::Comp),
            bypass: BoolParam::new("Bypass", false),
            threshold: FloatParam::new(
                "Threshold",
                (stages::compress::DEFAULT_THRESHOLD_DB + 60.0) / 60.0,
                linear(0.0, 1.0),
            )
            .with_step_size(0.01)
            .with_smoother(SmoothingStyle::Linear(30.0)),
            attack: FloatParam::new("Attack", stages::compress::DEFAULT_ATTACK, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0))
                .with_value_to_string(units::ms_display(stages::compress::attack_to_ms)),
            release: FloatParam::new(
                "Release",
                stages::compress::DEFAULT_RELEASE,
                linear(0.0, 1.0),
            )
            .with_step_size(0.01)
            .with_smoother(SmoothingStyle::Linear(30.0)),
            mix: FloatParam::new("Mix", stages::compress::DEFAULT_MIX, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            level_db: FloatParam::new("Level", 0.0, linear(-12.0, 12.0))
                .with_unit(" dB")
                .with_step_size(0.1)
                .with_smoother(SmoothingStyle::Linear(50.0))
                .with_value_to_string(formatters::v2s_f32_rounded(1)),
            makeup_db: FloatParam::new(
                "Makeup",
                stages::compress::DEFAULT_MAKEUP_DB,
                linear(0.0, 24.0),
            )
            .with_unit(" dB")
            .with_step_size(0.1)
            .with_smoother(SmoothingStyle::Linear(40.0))
            .with_value_to_string(formatters::v2s_f32_rounded(1)),
            ratio: FloatParam::new("Ratio", stages::compress::DEFAULT_RATIO, linear(1.0, 20.0))
                .with_step_size(0.1)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            knee: FloatParam::new("Knee", stages::compress::DEFAULT_KNEE, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            ceiling_db: FloatParam::new(
                "Ceiling",
                stages::limiter::DEFAULT_CEILING_DB,
                linear(-12.0, 0.0),
            )
            .with_unit(" dB")
            .with_step_size(0.1)
            .with_smoother(SmoothingStyle::Linear(30.0))
            .with_value_to_string(formatters::v2s_f32_rounded(1)),
            peak: FloatParam::new("Peak", stages::opto::DEFAULT_PEAK, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            opto_mode: EnumParam::new("Opto Mode", stages::opto::OptoMode::Compress),
            range: FloatParam::new("Range", stages::gate::DEFAULT_RANGE, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            depth: FloatParam::new("Depth", stages::swell::DEFAULT_DEPTH, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            editor_state: Arc::new(std::sync::RwLock::new(EditorState::new(940, 632))),
        }
    }
}

/// Fresh channel states. (No stage here needs a sample-rate prepare step,
/// so the argument exists to keep the box-family signature uniform.)
fn fresh_channels(_sample_rate: f32) -> [ChannelState; MAX_CHANNELS] {
    core::array::from_fn(|_| ChannelState::default())
}

impl Default for DynamicsDesk {
    fn default() -> Self {
        let sample_rate = 44_100.0;
        let desk = Self {
            params: Arc::new(DynamicsDeskParams::default()),
            sample_rate,
            channels: fresh_channels(sample_rate),
            last_mode: DeskMode::Comp,
            bypass_fade: 1.0,
            transition: Default::default(),
        };
        desk.snap_smoothers();
        desk
    }
}

impl DynamicsDesk {
    /// Snap every smoother to its default value. The host normally does
    /// this during `initialize()`; offline renders and unit tests have no
    /// host, and a smoother that never got its target sits at 0.0 forever
    /// (which silently turns the box into a dry passthrough).
    fn snap_smoothers(&self) {
        let params = &self.params;
        params.threshold.smoothed.reset(params.threshold.default_plain_value());
        params.attack.smoothed.reset(params.attack.default_plain_value());
        params.release.smoothed.reset(params.release.default_plain_value());
        params.mix.smoothed.reset(params.mix.default_plain_value());
        params.level_db.smoothed.reset(params.level_db.default_plain_value());
        params.makeup_db.smoothed.reset(params.makeup_db.default_plain_value());
        params.ratio.smoothed.reset(params.ratio.default_plain_value());
        params.knee.smoothed.reset(params.knee.default_plain_value());
        params.ceiling_db.smoothed.reset(params.ceiling_db.default_plain_value());
        params.peak.smoothed.reset(params.peak.default_plain_value());
        params.range.smoothed.reset(params.range.default_plain_value());
        params.depth.smoothed.reset(params.depth.default_plain_value());
    }

    fn read_knobs(&self) -> Knobs {
        let params = &self.params;
        Knobs {
            threshold: params.threshold.smoothed.next(),
            attack: params.attack.smoothed.next(),
            release: params.release.smoothed.next(),
            makeup: params.makeup_db.smoothed.next(),
            ratio: params.ratio.smoothed.next(),
            knee: params.knee.smoothed.next(),
            ceiling: params.ceiling_db.smoothed.next(),
            peak: params.peak.smoothed.next(),
            range: params.range.smoothed.next(),
            depth: params.depth.smoothed.next(),
        }
    }

    /// Reset every stage's state when the selected mode changes, so the
    /// newly selected stage starts from silence instead of a stale
    /// envelope.
    fn sync_mode(&mut self, mode: DeskMode) {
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
    fn dispatch(&mut self, mode: DeskMode, input: f32, channel_idx: usize) -> f32 {
        self.dispatch_channel(mode, input, channel_idx, &self.read_knobs())
    }

    fn dispatch_channel(
        &mut self,
        mode: DeskMode,
        input: f32,
        channel_idx: usize,
        k: &Knobs,
    ) -> f32 {
        let sample_rate = self.sample_rate;
        let params = &self.params;
        let channel = &mut self.channels[channel_idx];

        match mode {
            DeskMode::Comp => {
                let (out, _gr_db) = stages::compress::process(
                    input,
                    &mut channel.compress,
                    &stages::compress::Params {
                        // The macro sweeps SqueezeBox's -60..0 dB range.
                        threshold_db: -60.0 + k.threshold * 60.0,
                        ratio: k.ratio,
                        knee: k.knee,
                        attack_ms: stages::compress::attack_to_ms(k.attack),
                        release_ms: stages::compress::release_to_ms(k.release),
                        makeup_db: k.makeup,
                        mix: 1.0,
                    },
                    sample_rate,
                );
                out
            }
            DeskMode::Opto => {
                let (comp, _gr_db) = stages::opto::process(
                    input,
                    &mut channel.opto,
                    &stages::opto::Params { peak: k.peak, mode: params.opto_mode.value() },
                    sample_rate,
                );
                // OptoGlow applies makeup in its lib, not the stage.
                comp * db_to_gain(k.makeup)
            }
            DeskMode::Limiter => stages::limiter::process(
                input,
                &mut channel.limiter,
                &stages::limiter::Params {
                    ceiling_db: k.ceiling,
                    release: k.release,
                    // BrickWall's own makeup range stops at 12 dB.
                    makeup_db: k.makeup.min(12.0),
                },
                sample_rate,
            ),
            DeskMode::Gate => stages::gate::process(
                input,
                &mut channel.gate,
                &stages::gate::Params {
                    threshold: k.threshold,
                    release: k.release,
                    range: k.range,
                },
                sample_rate,
            ),
            DeskMode::Swell => stages::swell::process(
                input,
                &mut channel.swell,
                &stages::swell::Params {
                    threshold: k.threshold,
                    attack: k.attack,
                    release: k.release,
                    depth: k.depth,
                },
                sample_rate,
            ),
        }
    }

    /// The full effect path for one sample: state sync, stage dispatch,
    /// dry/wet mix, level trim, safety limit. Bypass crossfade happens
    /// above this, in `process()`.
    fn wet(&mut self, mode: DeskMode, input: f32, channel_idx: usize) -> f32 {
        self.begin_frame(mode)(input, channel_idx)
    }

    /// Advance shared smoothers once, then apply the same settings to both channels.
    fn begin_frame(&mut self, mode: DeskMode) -> impl FnMut(f32, usize) -> f32 + '_ {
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

impl Plugin for DynamicsDesk {
    const NAME: &'static str = "DynamicsDesk";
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

/// Draw DynamicsDesk's editor into `ui`.
///
/// The single copy of the drawing code: `Plugin::editor` wraps this in
/// the host's editor closure, and `ui_shots` paints it offscreen through
/// the same function, so a screenshot cannot drift from what the plugin
/// actually draws.
pub fn draw_ui(ui: &mut egui::Ui, setter: &ParamSetter, params: &DynamicsDeskParams) {
    pui::Palette::studio().apply(ui.ctx());
    let accent = egui::Color32::from_rgb(90, 170, 255);
    let background = egui::Color32::from_rgb(18, 22, 30);
    let band = egui::Color32::from_rgb(28, 36, 50);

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

            pui::Scenery::glitch_static(accent).paint(ui, rect);
            let mode = params.mode.value();
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.heading(egui::RichText::new("DYNAMICS DESK").color(accent).size(26.0));
                    ui.label(
                        egui::RichText::new("5-Mode Dynamics Station")
                            .size(12.0)
                            .color(egui::Color32::from_rgb(226, 234, 244)),
                    );
                });
                let preview = pui::Preview::Mix(params.mix.value());
                pui::draw_header_controls(ui, setter, &params.bypass, preview, accent);
            });
            ui.add_space(6.0);

            pui::draw_mode_tabs(ui, setter, &params.mode, DeskMode::all(), DeskMode::label, accent);
            ui.add_space(8.0);

            ui.columns(2, |cols| {
                pui::draw_group(&mut cols[0], "DYNAMICS", accent, |ui| {
                    ui.horizontal(|ui| {
                        ui.add_enabled_ui(mode.uses_threshold(), |ui| {
                            pui::draw_knob(
                                ui,
                                "Threshold",
                                &params.threshold,
                                setter,
                                accent,
                                KnobSize::large(),
                            );
                        });
                        ui.add_enabled_ui(mode.uses_attack(), |ui| {
                            pui::draw_knob(
                                ui,
                                "Attack",
                                &params.attack,
                                setter,
                                accent,
                                KnobSize::medium(),
                            );
                        });
                    });
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.add_enabled_ui(mode.uses_release(), |ui| {
                            pui::draw_knob(
                                ui,
                                "Release",
                                &params.release,
                                setter,
                                accent,
                                KnobSize::medium(),
                            );
                        });
                        ui.add_enabled_ui(mode.uses_makeup(), |ui| {
                            pui::draw_knob(
                                ui,
                                "Makeup",
                                &params.makeup_db,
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

impl ClapPlugin for DynamicsDesk {
    const CLAP_ID: &'static str = "com.dhaggerty.dynadesk";
    const CLAP_DESCRIPTION: Option<&'static str> =
        Some("DynamicsDesk: a 5-mode dynamics multi-effect box");
    const CLAP_MANUAL_URL: Option<&'static str> = None;
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] =
        &[ClapFeature::AudioEffect, ClapFeature::Stereo, ClapFeature::Compressor];
}

impl Vst3Plugin for DynamicsDesk {
    const VST3_CLASS_ID: [u8; 16] = *b"DhagDynDeskV1000";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] =
        &[Vst3SubCategory::Fx, Vst3SubCategory::Dynamics];
}

nice_export_clap!(DynamicsDesk);
nice_export_vst3!(DynamicsDesk);

// ---------------------------------------------------------------------------
// UI helpers
// ---------------------------------------------------------------------------

/// The active mode's extra controls. Only the knobs the selected stage
/// actually reads are shown; the params themselves always exist so their
/// IDs stay frozen.
fn draw_extras(
    ui: &mut egui::Ui,
    setter: &ParamSetter,
    params: &DynamicsDeskParams,
    mode: DeskMode,
    accent: egui::Color32,
) {
    match mode {
        DeskMode::Comp => {
            ui.horizontal_wrapped(|ui| {
                pui::draw_knob(ui, "Ratio", &params.ratio, setter, accent, KnobSize::medium());
                pui::draw_knob(ui, "Knee", &params.knee, setter, accent, KnobSize::medium());
            });
        }
        DeskMode::Opto => {
            let modes = [
                (stages::opto::OptoMode::Compress, "Compress"),
                (stages::opto::OptoMode::Limit, "Limit"),
            ];
            ui.horizontal_wrapped(|ui| {
                pui::draw_knob(ui, "Peak", &params.peak, setter, accent, KnobSize::medium());
            });
            draw_enum_row(ui, setter, &params.opto_mode, &modes, accent);
        }
        DeskMode::Limiter => {
            pui::draw_knob(ui, "Ceiling", &params.ceiling_db, setter, accent, KnobSize::medium());
        }
        DeskMode::Gate => {
            pui::draw_knob(ui, "Range", &params.range, setter, accent, KnobSize::medium());
        }
        DeskMode::Swell => {
            pui::draw_knob(ui, "Depth", &params.depth, setter, accent, KnobSize::medium());
        }
    }
}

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
                egui::Color32::from_rgb(18, 22, 30)
            } else {
                egui::Color32::from_rgb(226, 234, 244)
            });
            let button = egui::Button::new(text)
                .fill(if selected { accent } else { egui::Color32::from_rgb(28, 36, 50) })
                .min_size(egui::vec2(56.0, 22.0));
            if ui.add(button).clicked() {
                setter.begin_set_parameter(param);
                setter.set_parameter(param, value);
                setter.end_set_parameter(param);
            }
            ui.add_space(2.0);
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
    fn box_at_48k() -> DynamicsDesk {
        DynamicsDesk {
            sample_rate: 48_000.0,
            channels: fresh_channels(48_000.0),
            ..DynamicsDesk::default()
        }
    }

    #[test]
    fn every_mode_output_stays_bounded() {
        for mode in DeskMode::all() {
            let mut desk = box_at_48k();
            for i in 0..48_000 {
                let out = desk.wet(mode, input_sine(i), i % 2);
                assert!(out.abs() <= 2.1, "{:?} output ran away: {out}", mode);
            }
        }
    }

    #[test]
    fn every_mode_produces_signal() {
        // Guards against a mis-wired dispatch arm passing the bound test
        // by simply outputting silence. (The Gate starts closed on quiet
        // input, so run a loud sine — the gate opens as the envelope
        // follower catches up.)
        for mode in DeskMode::all() {
            let mut desk = box_at_48k();
            let mut energy = 0.0f32;
            for i in 0..48_000 {
                let out = desk.wet(mode, input_sine(i), i % 2);
                energy += out * out;
            }
            let rms = (energy / 48_000.0f32).sqrt();
            assert!(rms > 1e-3, "{:?} came out silent (rms {rms})", mode);
        }
    }

    #[test]
    fn mode_switch_starts_from_silence() {
        // Run the Comp hard so its envelope follower is charged, then
        // simulate the mode switch (sync_mode is what process_one calls
        // when params.mode changes) and confirm the stage behaves like a
        // never-used box. The param layer is host-owned, so the test
        // drives the switch mechanism directly.
        let mut switched = box_at_48k();
        for i in 0..48_000 {
            // wet() routes through sync_mode the way process() does, so
            // last_mode lands on Comp (dispatch alone would leave it at
            // the default and the reset would never fire).
            let _ = switched.wet(DeskMode::Comp, input_sine(i), 0);
        }
        switched.sync_mode(DeskMode::Gate);
        let after_switch = switched.dispatch(DeskMode::Comp, 0.5, 0);

        let mut fresh = box_at_48k();
        let first = fresh.dispatch(DeskMode::Comp, 0.5, 0);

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
            let mut desk = box_at_48k();
            let mut prev = 0.0f32;
            let mut max_delta = 0.0f32;
            let mut min_fade = 1.0f32;
            let mut end_fade = 0.0f32;
            for i in 0..2_400 {
                let input = 0.5 * (std::f32::consts::TAU * 220.0 * i as f32 / 48_000.0).sin();
                let wet = desk.process_one(input, 0);
                let stomped = match stomp {
                    Some((a, b)) => i >= a && i < b,
                    None => false,
                };
                let fade = desk.fade_step(stomped);
                min_fade = min_fade.min(fade);
                let out = DynamicsDesk::mix(input, wet, fade);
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
        pedal_shared::param_audit::assert_params_are_honest(&DynamicsDeskParams::default());
    }
}
