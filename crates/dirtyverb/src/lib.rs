use std::num::NonZeroU32;
use std::sync::Arc;

use nice_plug::prelude::*;
use pedal_shared::editor::{egui, pedal_editor, EditorState, PedalEguiEditor};
use pedal_shared::ui::{self as pui, KnobSize};
use pedal_shared::{db_to_gain, lerp, safety_limit};

mod stages;

const MAX_CHANNELS: usize = 2;

pub struct DirtyVerb {
    params: Arc<DirtyVerbParams>,
    sample_rate: f32,
    channels: [ChannelState; MAX_CHANNELS],
}

#[derive(Clone)]
struct ChannelState {
    driven: stages::driven::State,
    safety_env: f32,
}

impl Default for ChannelState {
    fn default() -> Self {
        Self { driven: stages::driven::State::default(), safety_env: 0.0 }
    }
}

#[derive(Params)]
struct DirtyVerbParams {
    #[id = "on-off"]
    on_off: BoolParam,

    #[id = "mix"]
    mix: FloatParam,

    #[id = "decay"]
    decay: FloatParam,

    #[id = "drive"]
    drive: FloatParam,

    #[id = "master-db"]
    master_db: FloatParam,

    #[persist = "editor-state"]
    editor_state: Arc<std::sync::RwLock<EditorState>>,
}

impl Default for DirtyVerbParams {
    fn default() -> Self {
        Self {
            on_off: BoolParam::new("On", true),
            mix: FloatParam::new(
                "Mix",
                stages::driven::DEFAULT_MIX,
                FloatRange::Linear { min: 0.0, max: 1.0 },
            )
            .with_step_size(0.01)
            .with_smoother(SmoothingStyle::Linear(20.0)),
            decay: FloatParam::new(
                "Decay",
                stages::driven::DEFAULT_DECAY,
                FloatRange::Linear { min: 0.0, max: 1.0 },
            )
            .with_step_size(0.01)
            .with_smoother(SmoothingStyle::Linear(20.0)),
            drive: FloatParam::new(
                "Drive",
                stages::driven::DEFAULT_DRIVE,
                FloatRange::Linear { min: 0.0, max: 1.0 },
            )
            .with_step_size(0.01)
            .with_smoother(SmoothingStyle::Linear(20.0)),
            master_db: FloatParam::new(
                "Master dB",
                stages::driven::DEFAULT_MASTER_DB,
                FloatRange::Linear { min: -24.0, max: 6.0 },
            )
            .with_unit(" dB")
            .with_step_size(0.1)
            .with_smoother(SmoothingStyle::Linear(50.0))
            .with_value_to_string(formatters::v2s_f32_rounded(1)),
            editor_state: Arc::new(std::sync::RwLock::new(EditorState::new(900, 560))),
        }
    }
}

impl Default for DirtyVerb {
    fn default() -> Self {
        Self {
            params: Arc::new(DirtyVerbParams::default()),
            sample_rate: 44_100.0,
            channels: core::array::from_fn(|_| ChannelState::default()),
        }
    }
}

impl Plugin for DirtyVerb {
    const NAME: &'static str = "DirtyVerb";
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
            pui::Palette::forge().apply(ui.ctx());
            egui::CentralPanel::default()
                .frame(
                    egui::Frame::default()
                        .fill(egui::Color32::from_rgb(14, 12, 18))
                        .inner_margin(egui::Margin::same(16)),
                )
                .show(ui, |ui| {
                    let rect = ui.max_rect();
                    let painter = ui.painter();
                    let top_band = egui::Rect::from_min_max(
                        rect.min,
                        egui::pos2(rect.max.x, rect.min.y + 76.0),
                    );
                    painter.rect_filled(rect, 14.0, egui::Color32::from_rgb(14, 12, 18));
                    painter.rect_filled(top_band, 14.0, egui::Color32::from_rgb(28, 20, 34));
                    painter.line_segment(
                        [
                            egui::pos2(rect.min.x + 8.0, rect.min.y + 76.0),
                            egui::pos2(rect.max.x - 8.0, rect.min.y + 76.0),
                        ],
                        egui::Stroke::new(1.6_f32, egui::Color32::from_rgb(220, 140, 110)),
                    );

                    let on = params.on_off.value();
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.heading(
                                egui::RichText::new("DIRTYVERB")
                                    .color(egui::Color32::from_rgb(220, 140, 110))
                                    .size(26.0),
                            );
                            ui.label(
                                egui::RichText::new("Driven Reverb")
                                    .size(12.0)
                                    .color(egui::Color32::from_rgb(215, 195, 185)),
                            );
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            pui::draw_status_chip(
                                ui,
                                "Tank",
                                if on { "On" } else { "Off" },
                                egui::Color32::from_rgb(220, 140, 110),
                            );
                        });
                    });
                    ui.add_space(6.0);

                    ui.columns(2, |cols| {
                        let accent = egui::Color32::from_rgb(220, 140, 110);
                        pui::draw_group(&mut cols[0], "THE TANK", accent, |ui| {
                            pui::draw_mode_toggle(ui, setter, &params.on_off, "Off", "On", accent);
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                pui::draw_knob(
                                    ui,
                                    "Mix",
                                    &params.mix,
                                    setter,
                                    accent,
                                    KnobSize::medium(),
                                );
                                pui::draw_knob(
                                    ui,
                                    "Decay",
                                    &params.decay,
                                    setter,
                                    accent,
                                    KnobSize::medium(),
                                );
                                pui::draw_knob(
                                    ui,
                                    "Drive",
                                    &params.drive,
                                    setter,
                                    egui::Color32::from_rgb(255, 190, 120),
                                    KnobSize::medium(),
                                );
                            });
                            ui.add_space(4.0);
                            pui::draw_knob(
                                ui,
                                "Master",
                                &params.master_db,
                                setter,
                                egui::Color32::from_rgb(255, 215, 150),
                                KnobSize::medium(),
                            );
                        });

                        pui::draw_group(&mut cols[1], "GRIT VIEW", accent, |ui| {
                            draw_grit(ui, &params);
                        });
                    });
                });
        })
    }

    fn activate(
        &mut self,
        _audio_io_layout: &AudioIOLayout,
        buffer_config: &BufferConfig,
        _context: &mut impl ActivateContext<Self>,
    ) -> bool {
        self.sample_rate = buffer_config.sample_rate;
        self.channels = core::array::from_fn(|_| ChannelState {
            driven: stages::driven::State::new(self.sample_rate),
            safety_env: 0.0,
        });
        self.reset();
        true
    }

    fn reset(&mut self) {
        for channel in &mut self.channels {
            channel.driven.clear();
            channel.safety_env = 0.0;
        }
    }

    fn process(
        &mut self,
        buffer: &mut Buffer,
        _aux: &mut AuxiliaryBuffers,
        _context: &mut impl ProcessContext<Self>,
    ) -> ProcessStatus {
        for frame in buffer.iter_samples() {
            let mix = self.params.mix.smoothed.next();
            let tank = stages::driven::Params {
                decay: self.params.decay.smoothed.next(),
                drive: self.params.drive.smoothed.next(),
            };
            let master = db_to_gain(self.params.master_db.smoothed.next());
            for (sample, channel) in frame.into_iter().zip(&mut self.channels) {
                let wet =
                    stages::driven::process(*sample, &mut channel.driven, &tank, self.sample_rate);
                if self.params.on_off.value() {
                    *sample = safety_limit(
                        lerp(*sample, wet, mix) * master,
                        &mut channel.safety_env,
                        1.0,
                        0.9975,
                    );
                }
            }
        }
        ProcessStatus::Normal
    }
}

impl ClapPlugin for DirtyVerb {
    const CLAP_ID: &'static str = "com.dhaggerty.dirtyverb";
    const CLAP_DESCRIPTION: Option<&'static str> = Some("DirtyVerb: A driven reverb");
    const CLAP_MANUAL_URL: Option<&'static str> = Some(Self::URL);
    const CLAP_SUPPORT_URL: Option<&'static str> = Some(Self::URL);
    const CLAP_FEATURES: &'static [ClapFeature] =
        &[ClapFeature::AudioEffect, ClapFeature::Stereo, ClapFeature::Reverb];
}

impl Vst3Plugin for DirtyVerb {
    const VST3_CLASS_ID: [u8; 16] = *b"DhagDirtyVbV1000";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] =
        &[Vst3SubCategory::Fx, Vst3SubCategory::Reverb];
}

nice_export_clap!(DirtyVerb);
nice_export_vst3!(DirtyVerb);

// ---------------------------------------------------------------------------
// UI helpers
// ---------------------------------------------------------------------------

/// Grit view: a decaying tail whose hairiness rises with the drive knob.
fn draw_grit(ui: &mut egui::Ui, params: &DirtyVerbParams) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(250.0, 170.0), egui::Sense::hover());
    let p = ui.painter();

    p.rect_filled(rect, 10.0, egui::Color32::from_rgb(11, 9, 14));
    p.rect_stroke(
        rect,
        10.0,
        egui::Stroke::new(1.2_f32, egui::Color32::from_rgb(130, 85, 70)),
        egui::StrokeKind::Outside,
    );
    p.text(
        egui::pos2(rect.left() + 10.0, rect.top() + 6.0),
        egui::Align2::LEFT_TOP,
        "GRIT",
        egui::FontId::proportional(9.5),
        egui::Color32::from_rgb(215, 195, 185),
    );

    let drive = params.drive.value();
    let decay = params.decay.value();

    // Decaying tail whose roughness follows the drive.
    let lane = egui::Rect::from_min_max(
        egui::pos2(rect.left() + 16.0, rect.top() + 30.0),
        egui::pos2(rect.right() - 16.0, rect.bottom() - 44.0),
    );
    let pts: Vec<egui::Pos2> = (0..=96)
        .map(|i| {
            let t = i as f32 / 96.0;
            let decay_env = (-t * 3.0 * (0.5 + decay * 0.5)).exp();
            let grit = ((t * 30.0 * (0.5 + drive)).sin() * 0.5) * drive * decay_env;
            let v = (decay_env + grit).clamp(-1.0, 1.0);
            egui::pos2(
                lerp(lane.left(), lane.right(), t),
                lane.center().y - v * (lane.height() * 0.42),
            )
        })
        .collect();
    p.add(egui::Shape::line(
        pts,
        egui::Stroke::new(1.6_f32, egui::Color32::from_rgb(220, 140, 110)),
    ));

    p.text(
        egui::pos2(rect.left() + 10.0, rect.bottom() - 12.0),
        egui::Align2::LEFT_BOTTOM,
        format!("drive {:.0}% · decay {:.0}%", drive * 100.0, decay * 100.0),
        egui::FontId::proportional(8.5),
        egui::Color32::from_rgb(185, 160, 145),
    );
}
