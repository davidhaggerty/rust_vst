//! The nine box targets both offline binaries drive: one `Stepper` wrapper
//! per box crate, built through the crate's own `render` entry points.

use std::sync::Arc;

use nice_plug::prelude::*;

/// One frame of a box at a fixed sample rate.
pub trait Stepper {
    /// Route one stereo frame through `mode`, exactly as the host would.
    fn frame(&mut self, mode: &str, left: f32, right: f32) -> (f32, f32);

    /// The box's parameter surface, for probes that set knobs the way a host
    /// does (through `ParamPtr`, not field access).
    fn params(&self) -> Arc<dyn Params>;

    /// The box's sample rate.
    fn sample_rate(&self) -> f32;

    /// One block through the box's real `Plugin::process`, mock host included.
    fn process_block(&mut self, left: &mut [f32], right: &mut [f32]);

    /// Select `mode` on the box's mode parameter through the real parameter
    /// surface (a normalized index, exactly what a host writes). Returns false
    /// when the key is unknown.
    fn select_mode_param(&mut self, mode: &str) -> bool;
}

// Keep golden keys unchanged, but never use a path separator in probe keys.
fn probe_key(key: String) -> String {
    key.replace('/', "-")
}

pub type Build = fn(f32) -> Box<dyn Stepper>;

pub struct Target {
    pub name: &'static str,
    pub modes: Vec<String>,
    pub build: Build,
}

/// Build a [`Stepper`] wrapper for one box crate. Every box exposes the same
/// two offline entry points in its `render` module (`box_at`, `render_frame`),
/// so the wrapper differs only in the type names.
macro_rules! box_target {
    ($stepper:ident, $krate:ident, $box:path, $mode:path) => {
        pub struct $stepper {
            inner: $box,
            modes: Vec<(String, $mode)>,
            selected: usize,
            sample_rate: f32,
        }

        impl $stepper {
            pub fn new(rate: f32) -> Self {
                Self {
                    inner: $krate::render::box_at(rate),
                    modes: <$mode>::all()
                        .into_iter()
                        .map(|mode| (probe_key($krate::render::mode_key(mode)), mode))
                        .collect(),
                    selected: 0,
                    sample_rate: rate,
                }
            }
        }

        impl Stepper for $stepper {
            fn frame(&mut self, mode: &str, left: f32, right: f32) -> (f32, f32) {
                if self.modes[self.selected].0 != mode {
                    self.selected = self
                        .modes
                        .iter()
                        .position(|(key, _)| key == mode)
                        .unwrap_or_else(|| panic!("unknown mode key: {mode}"));
                }
                $krate::render::render_frame(
                    &mut self.inner,
                    self.modes[self.selected].1,
                    left,
                    right,
                )
            }

            fn params(&self) -> Arc<dyn Params> {
                Plugin::params(&self.inner)
            }

            fn sample_rate(&self) -> f32 {
                self.sample_rate
            }

            fn process_block(&mut self, left: &mut [f32], right: &mut [f32]) {
                crate::probe::run_process_block(&mut self.inner, left, right, self.sample_rate);
            }

            fn select_mode_param(&mut self, mode: &str) -> bool {
                let Some((_, variant)) = self.modes.iter().find(|(key, _)| key == mode) else {
                    return false;
                };
                let steps = (<$mode as Enum>::variants().len() - 1).max(1);
                crate::probe::set_normalized(
                    &self.params(),
                    "mode",
                    variant.to_index() as f32 / steps as f32,
                    self.sample_rate,
                )
            }
        }
    };
}

box_target!(DirtStepper, dirtbox, dirtbox::DirtBox, dirtbox::DirtMode);
box_target!(TimeStepper, timemachine, timemachine::TimeMachine, timemachine::TimeMode);
box_target!(HallStepper, hallpass, hallpass::HallPass, hallpass::HallMode);
box_target!(ModStepper, modpod, modpod::ModPod, modpod::ModMode);
box_target!(QueenStepper, filterqueen, filterqueen::FilterQueen, filterqueen::QueenMode);
box_target!(WitchStepper, pitchwitch, pitchwitch::PitchWitch, pitchwitch::WitchMode);
box_target!(DeskStepper, dynadesk, dynadesk::DynamicsDesk, dynadesk::DeskMode);
box_target!(GlitchStepper, glitchfab, glitchfab::GlitchFab, glitchfab::GlitchMode);
box_target!(StripStepper, utilstrip, utilstrip::UtilityStrip, utilstrip::UtilMode);

pub fn all_targets() -> Vec<Target> {
    vec![
        Target {
            name: "dirtbox",
            modes: dirtbox::render::mode_keys(),
            build: |rate| Box::new(DirtStepper::new(rate)),
        },
        Target {
            name: "timemachine",
            modes: timemachine::render::mode_keys(),
            build: |rate| Box::new(TimeStepper::new(rate)),
        },
        Target {
            name: "hallpass",
            modes: hallpass::render::mode_keys(),
            build: |rate| Box::new(HallStepper::new(rate)),
        },
        Target {
            name: "modpod",
            modes: modpod::render::mode_keys(),
            build: |rate| Box::new(ModStepper::new(rate)),
        },
        Target {
            name: "filterqueen",
            modes: filterqueen::render::mode_keys(),
            build: |rate| Box::new(QueenStepper::new(rate)),
        },
        Target {
            name: "pitchwitch",
            modes: pitchwitch::render::mode_keys(),
            build: |rate| Box::new(WitchStepper::new(rate)),
        },
        Target {
            name: "dynadesk",
            modes: dynadesk::render::mode_keys(),
            build: |rate| Box::new(DeskStepper::new(rate)),
        },
        Target {
            name: "glitchfab",
            modes: glitchfab::render::mode_keys(),
            build: |rate| Box::new(GlitchStepper::new(rate)),
        },
        Target {
            name: "utilstrip",
            modes: utilstrip::render::mode_keys().into_iter().map(probe_key).collect(),
            build: |rate| Box::new(StripStepper::new(rate)),
        },
    ]
}
