//! Dirt Box — an 8-in-1 drive multi-effect. One `DirtMode` enum param picks
//! which stage chain runs; every mode is a verbatim copy of the source pedal,
//! whose crate has since been retired (see AGENTS.md, "Multifx boxes").
//!
//! Mode ↔ source pedal:
//! Fuzz ← flux_pedal, GatedFuzz ← velcro, Octave ← octofuzz, Metal ←
//! irondrive, Overdrive ← sundrive, Boost ← pureboost, BassSat ←
//! bassforge, TubeScreamer ← tube-screamer.

use std::num::NonZeroU32;
use std::sync::Arc;

use nice_plug::prelude::*;
use pedal_shared::editor::{egui, pedal_editor, EditorState, PedalEguiEditor};
use pedal_shared::ui::{self as pui, KnobSize};
use pedal_shared::{db_to_gain, lerp, safety_limit};

pub mod render;
mod stages;

const MAX_CHANNELS: usize = 2;

/// The eight drive flavors in the box. The `#[id]`s freeze at first release:
/// they are what hosts store in automation lanes.
#[derive(Enum, Clone, Copy, PartialEq, Eq, Debug)]
pub enum DirtMode {
    #[id = "fuzz"]
    Fuzz,
    #[id = "gated-fuzz"]
    GatedFuzz,
    #[id = "octave"]
    Octave,
    #[id = "metal"]
    Metal,
    #[id = "overdrive"]
    Overdrive,
    #[id = "boost"]
    Boost,
    #[id = "bass-sat"]
    BassSat,
    #[id = "tube-screamer"]
    TubeScreamer,
}

impl DirtMode {
    pub fn label(self) -> &'static str {
        match self {
            DirtMode::Fuzz => "Fuzz",
            DirtMode::GatedFuzz => "Gated Fuzz",
            DirtMode::Octave => "Octave",
            DirtMode::Metal => "Metal",
            DirtMode::Overdrive => "Overdrive",
            DirtMode::Boost => "Boost",
            DirtMode::BassSat => "Bass Sat",
            DirtMode::TubeScreamer => "Tube Screamer",
        }
    }

    pub fn all() -> [DirtMode; 8] {
        [
            DirtMode::Fuzz,
            DirtMode::GatedFuzz,
            DirtMode::Octave,
            DirtMode::Metal,
            DirtMode::Overdrive,
            DirtMode::Boost,
            DirtMode::BassSat,
            DirtMode::TubeScreamer,
        ]
    }

    /// The Gate knob only feeds stages that have a gate.
    fn uses_gate(self) -> bool {
        matches!(self, DirtMode::Fuzz | DirtMode::GatedFuzz | DirtMode::Metal)
    }

    /// The Octave knob only feeds the two octave-capable stages.
    fn uses_octave(self) -> bool {
        matches!(self, DirtMode::Fuzz | DirtMode::Octave)
    }

    /// Bass and Squash only shape the bassforge stage.
    fn uses_sat(self) -> bool {
        self == DirtMode::BassSat
    }
}

pub struct DirtBox {
    params: Arc<DirtBoxParams>,
    sample_rate: f32,
    channels: [ChannelState; MAX_CHANNELS],
    /// The mode the channel states were last reset for, so switching modes
    /// starts the new stage from silence instead of a stale buffer.
    last_mode: DirtMode,
    /// Bypass crossfade weight: 1.0 = fully wet, 0.0 = fully dry.
    bypass_fade: f32,
    transition: pedal_shared::ModeTransition,
    oversampling: bool,
}

#[derive(Clone)]
struct ChannelState {
    fuzz: stages::fuzz::State,
    gated_fuzz: stages::gated_fuzz::State,
    octave: stages::octave::State,
    metal: stages::metal::State,
    overdrive: stages::overdrive::State,
    boost: stages::boost::State,
    bass_sat: stages::bass_sat::State,
    tube_screamer: stages::tube_screamer::State,
    up: pedal_shared::HalfBand2x,
    down: pedal_shared::HalfBand2x,
    safety_env: f32,
}

impl Default for ChannelState {
    fn default() -> Self {
        Self {
            fuzz: stages::fuzz::State::default(),
            gated_fuzz: stages::gated_fuzz::State::default(),
            octave: stages::octave::State::default(),
            metal: stages::metal::State::default(),
            overdrive: stages::overdrive::State::default(),
            boost: stages::boost::State::default(),
            bass_sat: stages::bass_sat::State::default(),
            tube_screamer: stages::tube_screamer::State::default(),
            up: Default::default(),
            down: Default::default(),
            safety_env: 0.0,
        }
    }
}

#[derive(Params)]
pub struct DirtBoxParams {
    #[id = "mode"]
    mode: EnumParam<DirtMode>,

    #[id = "bypass"]
    bypass: BoolParam,

    #[id = "drive"]
    drive: FloatParam,

    #[id = "tone"]
    tone: FloatParam,

    #[id = "gate"]
    gate: FloatParam,

    #[id = "octave"]
    octave: FloatParam,

    #[id = "bass"]
    bass: FloatParam,

    #[id = "squash"]
    squash: FloatParam,

    #[id = "level-db"]
    level_db: FloatParam,

    #[id = "mix"]
    mix: FloatParam,

    #[id = "oversample"]
    oversample: BoolParam,

    #[persist = "editor-state"]
    editor_state: Arc<std::sync::RwLock<EditorState>>,
}

impl Default for DirtBoxParams {
    fn default() -> Self {
        Self {
            mode: EnumParam::new("Mode", DirtMode::Overdrive),
            oversample: BoolParam::new("2x Oversampling", false),
            bypass: BoolParam::new("Bypass", false),
            drive: FloatParam::new(
                "Drive",
                stages::overdrive::DEFAULT_DRIVE,
                FloatRange::Linear { min: 0.0, max: 1.0 },
            )
            .with_step_size(0.01)
            .with_smoother(SmoothingStyle::Linear(20.0)),
            tone: FloatParam::new(
                "Tone",
                stages::fuzz::DEFAULT_TONE,
                FloatRange::Linear { min: 0.0, max: 1.0 },
            )
            .with_step_size(0.01)
            .with_smoother(SmoothingStyle::Linear(30.0)),
            gate: FloatParam::new(
                "Gate",
                stages::fuzz::DEFAULT_GATE,
                FloatRange::Linear { min: 0.0, max: 1.0 },
            )
            .with_step_size(0.01)
            .with_smoother(SmoothingStyle::Linear(30.0)),
            octave: FloatParam::new(
                "Octave",
                stages::fuzz::DEFAULT_OCTAVE,
                FloatRange::Linear { min: 0.0, max: 1.0 },
            )
            .with_step_size(0.01)
            .with_smoother(SmoothingStyle::Linear(30.0)),
            bass: FloatParam::new(
                "Bass",
                stages::bass_sat::DEFAULT_BASS,
                FloatRange::Linear { min: 0.0, max: 1.0 },
            )
            .with_step_size(0.01)
            .with_smoother(SmoothingStyle::Linear(30.0)),
            squash: FloatParam::new(
                "Squash",
                stages::bass_sat::DEFAULT_SQUASH,
                FloatRange::Linear { min: 0.0, max: 1.0 },
            )
            .with_step_size(0.01)
            .with_smoother(SmoothingStyle::Linear(30.0)),
            level_db: FloatParam::new(
                "Level",
                stages::gated_fuzz::DEFAULT_MASTER_DB,
                FloatRange::Linear { min: -12.0, max: 12.0 },
            )
            .with_unit(" dB")
            .with_step_size(0.1)
            .with_smoother(SmoothingStyle::Linear(50.0))
            .with_value_to_string(formatters::v2s_f32_rounded(1)),
            mix: FloatParam::new(
                "Mix",
                stages::bass_sat::DEFAULT_MIX,
                FloatRange::Linear { min: 0.0, max: 1.0 },
            )
            .with_step_size(0.01)
            .with_smoother(SmoothingStyle::Linear(30.0)),
            editor_state: Arc::new(std::sync::RwLock::new(EditorState::new(900, 592))),
        }
    }
}

/// Fresh channel states for `sample_rate` — the TS stage's fixed cutoffs
/// (720 Hz trim / 30 Hz DC block) only exist once `prepare` has run.
fn fresh_channels(sample_rate: f32) -> [ChannelState; MAX_CHANNELS] {
    let mut channels: [ChannelState; MAX_CHANNELS] =
        core::array::from_fn(|_| ChannelState::default());
    for channel in &mut channels {
        stages::tube_screamer::prepare(&mut channel.tube_screamer, sample_rate);
    }
    channels
}

impl Default for DirtBox {
    fn default() -> Self {
        let sample_rate = 44_100.0;
        let dirt = Self {
            params: Arc::new(DirtBoxParams::default()),
            sample_rate,
            channels: fresh_channels(sample_rate),
            last_mode: DirtMode::Overdrive,
            bypass_fade: 1.0,
            transition: Default::default(),
            oversampling: false,
        };
        dirt.snap_smoothers();
        dirt
    }
}

#[derive(Clone, Copy)]
struct Knobs {
    drive: f32,
    tone: f32,
    gate: f32,
    octave: f32,
    bass: f32,
    squash: f32,
}

impl DirtBox {
    /// Snap every smoother to its default value. The host normally does
    /// this during `initialize()`; offline renders and unit tests have no
    /// host, and a smoother that never got its target sits at 0.0 forever
    /// (which silently turns the box into a dry passthrough).
    fn snap_smoothers(&self) {
        let params = &self.params;
        params.drive.smoothed.reset(params.drive.default_plain_value());
        params.tone.smoothed.reset(params.tone.default_plain_value());
        params.gate.smoothed.reset(params.gate.default_plain_value());
        params.octave.smoothed.reset(params.octave.default_plain_value());
        params.bass.smoothed.reset(params.bass.default_plain_value());
        params.squash.smoothed.reset(params.squash.default_plain_value());
        params.level_db.smoothed.reset(params.level_db.default_plain_value());
        params.mix.smoothed.reset(params.mix.default_plain_value());
    }
}

impl DirtBox {
    /// Run one sample through the selected mode's stage chain. The shared
    /// macros map onto each stage's own params; stages that carry their own
    /// output trim get their neutral default because the box's Level knob
    /// is the single output trim.
    #[cfg(test)]
    fn dispatch(&mut self, mode: DirtMode, input: f32, channel_idx: usize) -> f32 {
        self.dispatch_channel(mode, input, channel_idx, &self.read_knobs())
    }

    fn read_knobs(&self) -> Knobs {
        Knobs {
            drive: self.params.drive.smoothed.next(),
            tone: self.params.tone.smoothed.next(),
            gate: self.params.gate.smoothed.next(),
            octave: self.params.octave.smoothed.next(),
            bass: self.params.bass.smoothed.next(),
            squash: self.params.squash.smoothed.next(),
        }
    }

    fn dispatch_channel(
        &mut self,
        mode: DirtMode,
        input: f32,
        channel_idx: usize,
        k: &Knobs,
    ) -> f32 {
        let Knobs { drive, tone, gate, octave, bass, squash } = *k;
        let sample_rate = self.stage_rate();
        let channel = &mut self.channels[channel_idx];

        match mode {
            DirtMode::Fuzz => stages::fuzz::process(
                input,
                &mut channel.fuzz,
                sample_rate,
                stages::fuzz::Params {
                    tone,
                    level: drive,
                    gate,
                    octave,
                    mode_velcro: stages::fuzz::DEFAULT_MODE_VELCRO,
                },
            ),
            DirtMode::GatedFuzz => stages::gated_fuzz::process(
                input,
                &mut channel.gated_fuzz,
                &stages::gated_fuzz::Params {
                    fuzz: drive,
                    gate,
                    tone,
                    level_db: stages::gated_fuzz::DEFAULT_LEVEL_DB,
                },
                sample_rate,
            ),
            DirtMode::Octave => stages::octave::process(
                input,
                &mut channel.octave,
                &stages::octave::Params { fuzz: drive, octave, tone },
                sample_rate,
            ),
            DirtMode::Metal => stages::metal::process(
                input,
                &mut channel.metal,
                &stages::metal::Params {
                    gain: drive,
                    tone,
                    gate,
                    level_db: stages::metal::DEFAULT_LEVEL_DB,
                },
                sample_rate,
            ),
            DirtMode::Overdrive => stages::overdrive::process(
                input,
                &mut channel.overdrive,
                &stages::overdrive::Params {
                    drive,
                    tone,
                    level_db: stages::overdrive::DEFAULT_LEVEL_DB,
                },
                sample_rate,
            ),
            DirtMode::Boost => stages::boost::process(
                input,
                &mut channel.boost,
                &stages::boost::Params { gain_db: drive * 24.0, tone },
                sample_rate,
            ),
            DirtMode::BassSat => stages::bass_sat::process(
                input,
                &mut channel.bass_sat,
                sample_rate,
                stages::bass_sat::Params {
                    dark: tone,
                    bass,
                    drive,
                    squash,
                    mix: stages::bass_sat::DEFAULT_MIX,
                    mode_brutal: stages::bass_sat::DEFAULT_MODE_BRUTAL,
                },
            ),
            DirtMode::TubeScreamer => stages::tube_screamer::process(
                input,
                &mut channel.tube_screamer,
                sample_rate,
                stages::tube_screamer::Params { drive, tone, level: 1.0 },
            ),
        }
    }

    fn stage_rate(&self) -> f32 {
        if self.oversampling {
            self.sample_rate * 2.0
        } else {
            self.sample_rate
        }
    }

    /// Reset every stage's state when the selected mode changes, so the
    /// newly selected stage starts from silence instead of a stale buffer.
    fn sync_mode(&mut self, mode: DirtMode) {
        let oversample = self.params.oversample.value();
        if mode != self.last_mode || self.oversampling != oversample {
            self.oversampling = oversample;
            self.channels = fresh_channels(self.stage_rate());
            self.last_mode = mode;
        }
    }

    /// The full effect path for one sample in `mode`: state sync, stage
    /// dispatch, dry/wet mix, level trim, safety limit. Bypass crossfade
    /// happens above this, in `process()`.
    fn wet(&mut self, mode: DirtMode, input: f32, channel_idx: usize) -> f32 {
        self.begin_frame(mode)(input, channel_idx)
    }

    /// Advance shared smoothers once, then apply the same settings to both channels.
    fn begin_frame(&mut self, mode: DirtMode) -> impl FnMut(f32, usize) -> f32 + '_ {
        self.sync_mode(mode);
        let mix = self.params.mix.smoothed.next();
        let gain = db_to_gain(self.params.level_db.smoothed.next());
        let knobs = self.read_knobs();
        move |input, channel_idx| {
            let mixed = if self.oversampling {
                let pair = self.channels[channel_idx].up.up(input);
                let processed = pair.map(|x| {
                    let wet = self.dispatch_channel(mode, x, channel_idx, &knobs);
                    lerp(x, wet, mix)
                });
                let down = self.channels[channel_idx].down.down(processed);
                // Keep a zero Mix transparent, including the filter phase.
                lerp(input, down, (mix * 20.0).min(1.0))
            } else {
                lerp(input, self.dispatch_channel(mode, input, channel_idx, &knobs), mix)
            };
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

impl Plugin for DirtBox {
    const NAME: &'static str = "DirtBox";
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
        self.channels = fresh_channels(self.stage_rate());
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

/// Draw DirtBox's editor into `ui`.
///
/// The single copy of the drawing code: `Plugin::editor` wraps this in the
/// host's editor closure, and `ui_shots` paints it offscreen through the same
/// function, so a screenshot cannot drift from what the plugin actually draws.
pub fn draw_ui(ui: &mut egui::Ui, setter: &ParamSetter, params: &DirtBoxParams) {
    pui::Palette::forge().apply(ui.ctx());
    let accent = egui::Color32::from_rgb(242, 185, 119);

    egui::CentralPanel::default()
        .frame(
            egui::Frame::default()
                .fill(egui::Color32::from_rgb(18, 16, 14))
                .inner_margin(egui::Margin::same(16)),
        )
        .show(ui, |ui| {
            let rect = ui.max_rect();
            let painter = ui.painter();
            let top_band =
                egui::Rect::from_min_max(rect.min, egui::pos2(rect.max.x, rect.min.y + 76.0));
            painter.rect_filled(rect, 14.0, egui::Color32::from_rgb(18, 16, 14));
            painter.rect_filled(top_band, 14.0, egui::Color32::from_rgb(40, 34, 24));
            painter.line_segment(
                [
                    egui::pos2(rect.min.x + 8.0, rect.min.y + 76.0),
                    egui::pos2(rect.max.x - 8.0, rect.min.y + 76.0),
                ],
                egui::Stroke::new(1.6_f32, accent),
            );

            pui::Scenery::desert_dusk(accent).paint(ui, rect);

            let mode = params.mode.value();
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.heading(egui::RichText::new("DIRT BOX").color(accent).size(26.0));
                    ui.label(
                        egui::RichText::new("8-in-1 Drive Station")
                            .size(12.0)
                            .color(egui::Color32::from_rgb(230, 218, 190)),
                    );
                });
                let preview = pui::Preview::Mix(params.mix.value());
                pui::draw_header_controls(ui, setter, &params.bypass, preview, accent);
            });
            ui.add_space(6.0);

            pui::draw_mode_tabs(ui, setter, &params.mode, DirtMode::all(), DirtMode::label, accent);
            ui.add_space(8.0);

            ui.columns(2, |cols| {
                pui::draw_group_filled(&mut cols[0], "SHAPE", accent, pui::PANEL_HEIGHT, |ui| {
                    ui.horizontal(|ui| {
                        pui::draw_knob(
                            ui,
                            "Drive",
                            &params.drive,
                            setter,
                            accent,
                            KnobSize::large(),
                        );
                        pui::draw_knob(
                            ui,
                            "Tone",
                            &params.tone,
                            setter,
                            accent,
                            KnobSize::medium(),
                        );
                    });
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.add_enabled_ui(mode.uses_gate(), |ui| {
                            pui::draw_knob(
                                ui,
                                "Gate",
                                &params.gate,
                                setter,
                                accent,
                                KnobSize::medium(),
                            );
                        });
                        ui.add_enabled_ui(mode.uses_octave(), |ui| {
                            pui::draw_knob(
                                ui,
                                "Octave",
                                &params.octave,
                                setter,
                                accent,
                                KnobSize::medium(),
                            );
                        });
                    });
                });

                pui::draw_group_filled(
                    &mut cols[1],
                    "SATURATION",
                    accent,
                    pui::PANEL_HEIGHT,
                    |ui| {
                        ui.add_enabled_ui(mode.uses_sat(), |ui| {
                            ui.horizontal(|ui| {
                                pui::draw_knob(
                                    ui,
                                    "Bass",
                                    &params.bass,
                                    setter,
                                    accent,
                                    KnobSize::medium(),
                                );
                                pui::draw_knob(
                                    ui,
                                    "Squash",
                                    &params.squash,
                                    setter,
                                    accent,
                                    KnobSize::medium(),
                                );
                            });
                        });
                    },
                );
            });
            ui.add_space(6.0);
            ui.add_space(6.0);

            ui.horizontal(|ui| {
                pui::draw_knob(ui, "Level", &params.level_db, setter, accent, KnobSize::medium());
                pui::draw_knob(ui, "Mix", &params.mix, setter, accent, KnobSize::medium());
                pui::draw_mode_toggle(ui, setter, &params.oversample, "1x", "2x", accent);
            });
        });
}

impl ClapPlugin for DirtBox {
    const CLAP_ID: &'static str = "com.dhaggerty.dirtbox";
    const CLAP_DESCRIPTION: Option<&'static str> =
        Some("DirtBox: an 8-in-1 drive multi-effect box");
    const CLAP_MANUAL_URL: Option<&'static str> = None;
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] =
        &[ClapFeature::AudioEffect, ClapFeature::Stereo, ClapFeature::Distortion];
}

impl Vst3Plugin for DirtBox {
    const VST3_CLASS_ID: [u8; 16] = *b"DhagDirtBoxV1000";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] =
        &[Vst3SubCategory::Fx, Vst3SubCategory::Distortion];
}

nice_export_clap!(DirtBox);
nice_export_vst3!(DirtBox);

// ---------------------------------------------------------------------------
// UI helpers
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn input_sine(i: usize) -> f32 {
        0.9 * (std::f32::consts::TAU * 220.0 * i as f32 / 48_000.0).sin()
    }

    /// A box running at 48 kHz with fresh channel states.
    fn box_at_48k() -> DirtBox {
        DirtBox { sample_rate: 48_000.0, channels: fresh_channels(48_000.0), ..DirtBox::default() }
    }

    #[test]
    fn every_mode_output_stays_bounded() {
        for mode in DirtMode::all() {
            let mut dirt = box_at_48k();
            for i in 0..4_800 {
                // The wet path is what reaches the DAW (dispatch + mix +
                // level + safety limit); raw Boost dispatch is a linear
                // gain stage and may exceed the safety ceiling by design.
                let out = dirt.wet(mode, input_sine(i), i % 2);
                assert!(out.abs() <= 2.1, "{:?} output ran away: {out}", mode);
            }
        }
    }

    #[test]
    fn every_mode_produces_signal() {
        // Guards against a mis-wired dispatch arm passing the bound test by
        // simply outputting silence.
        for mode in DirtMode::all() {
            let mut dirt = box_at_48k();
            let mut energy = 0.0f32;
            for i in 0..4_800 {
                let out = dirt.dispatch(mode, input_sine(i), i % 2);
                energy += out * out;
            }
            let rms = (energy / 4_800.0f32).sqrt();
            assert!(rms > 1e-3, "{:?} came out silent (rms {rms})", mode);
        }
    }

    #[test]
    fn mode_switch_starts_from_silence() {
        // Run the Metal stage hard so its gate envelope and clipper state are
        // dirty, then simulate the mode switch (sync_mode is what process_one
        // calls when params.mode changes) and confirm the stage behaves like
        // a never-used box. The param layer is host-owned, so the test drives
        // the switch mechanism directly.
        let mut switched = box_at_48k();
        for i in 0..4_800 {
            let _ = switched.dispatch(DirtMode::Metal, input_sine(i), 0);
        }
        switched.sync_mode(DirtMode::Metal);
        // A constant mid-level input: with a fresh gate the first sample is
        // squashed, with a stale open envelope it would not be.
        let after_switch = switched.dispatch(DirtMode::Metal, 0.5, 0);

        let mut fresh = box_at_48k();
        let first = fresh.dispatch(DirtMode::Metal, 0.5, 0);

        assert!(
            (after_switch - first).abs() < 1e-6,
            "stale state survived the mode switch: {after_switch} vs {first}"
        );
    }

    #[test]
    fn bypass_fade_is_click_free() {
        // Drive the effect hard so |wet - dry| is large — exactly when a hard
        // bypass switch clicks the loudest. Ported from the tube-screamer
        // crate, where the fade was born.
        let run = |stomp: Option<(usize, usize)>| -> (f32, f32, f32) {
            let mut dirt = box_at_48k();
            let mut prev = 0.0f32;
            let mut max_delta = 0.0f32;
            let mut min_fade = 1.0f32;
            let mut end_fade = 0.0f32;
            for i in 0..2_400 {
                let input = 0.5 * (std::f32::consts::TAU * 220.0 * i as f32 / 48_000.0).sin();
                let wet = dirt.process_one(input, 0);
                let stomped = match stomp {
                    Some((a, b)) => i >= a && i < b,
                    None => false,
                };
                let fade = dirt.fade_step(stomped);
                min_fade = min_fade.min(fade);
                let out = DirtBox::mix(input, wet, fade);
                max_delta = max_delta.max((out - prev).abs());
                prev = out;
                end_fade = fade;
            }
            (max_delta, min_fade, end_fade)
        };

        let (clean_max, _, _) = run(None);
        let (stomp_max, stomp_min_fade, stomp_end_fade) = run(Some((480, 1_440)));

        // A hard switch would jump straight from wet to dry in one sample;
        // the ~5 ms ramp adds at most ~0.02 per sample instead.
        assert!(
            stomp_max <= clean_max + 0.02,
            "bypass click: stomp delta {stomp_max} vs clean {clean_max}"
        );
        // The fade actually reached both endpoints: fully dry mid-take, fully
        // wet at the end.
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
        pedal_shared::param_audit::assert_params_are_honest(&DirtBoxParams::default());
    }
}
