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
                        .map(|mode| ($krate::render::mode_key(mode), mode))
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
                let Some(index) = self.modes.iter().position(|(key, _)| key == mode) else {
                    return false;
                };
                let steps = (self.modes.len() - 1).max(1);
                crate::probe::set_normalized(
                    &self.params(),
                    "mode",
                    index as f32 / steps as f32,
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
            modes: utilstrip::render::mode_keys(),
            build: |rate| Box::new(StripStepper::new(rate)),
        },
    ]
}

#[test]
fn stereo_bypass_is_independent_of_host_block_size() {
    for target in all_targets() {
        let run = |block| {
            let mut plugin = (target.build)(48000.0);
            let params = plugin.params();
            assert!(crate::probe::set_normalized(&params, "bypass", 1.0, 48000.0));
            let mut l = [0.25; 320];
            let mut r = [-0.125; 320];
            for (left, right) in l.chunks_mut(block).zip(r.chunks_mut(block)) {
                plugin.process_block(left, right);
            }
            (l, r)
        };
        let (l, r) = run(320);
        let (a, b) = run(17);
        for i in 0..320 {
            assert_eq!((l[i], r[i]), (a[i], b[i]), "{} frame {i}", target.name);
            if i >= 241 {
                assert_eq!((l[i], r[i]), (0.25, -0.125));
            }
        }
    }
}

#[test]
fn mode_switch_matches_previous_stereo_output() {
    for target in all_targets() {
        let mut plugin = (target.build)(48000.0);
        let mut previous: Option<(f32, f32)> = None;
        for mode in target.modes {
            let first = plugin.frame(&mode, -0.35, 0.15);
            if let Some((l, r)) = previous {
                assert!(
                    (first.0 - l).abs() < 1e-6 && (first.1 - r).abs() < 1e-6,
                    "{} {mode}",
                    target.name
                );
            }
            for _ in 0..512 {
                previous = Some(plugin.frame(&mode, 0.3, -0.2));
            }
        }
    }
}

#[test]
fn oversampling_reduces_folded_third_harmonic() {
    let measure = |enabled: bool| {
        let mut plugin = DirtStepper::new(48000.0);
        assert!(plugin.select_mode_param("overdrive"));
        assert!(crate::probe::set_normalized(
            &plugin.params(),
            "oversample",
            if enabled { 1.0 } else { 0.0 },
            48000.0
        ));
        assert!(crate::probe::set_normalized(&plugin.params(), "drive", 1.0, 48000.0));
        let mut l: Vec<_> = (0..9600)
            .map(|i| 0.7 * (std::f32::consts::TAU * (i % 48) as f32 * 10.0 / 48.0).sin())
            .collect();
        let mut r = l.clone();
        plugin.process_block(&mut l, &mut r);
        let bin = |khz: f32| {
            let mut a = 0.0;
            let mut b = 0.0;
            for (i, x) in l[4800..].iter().enumerate() {
                let phase = std::f32::consts::TAU * (i % 48) as f32 * khz / 48.0;
                a += x * phase.cos();
                b += x * phase.sin();
            }
            a.hypot(b)
        };
        bin(18.0) / bin(10.0)
    };
    let native = measure(false);
    let twice = measure(true);
    assert!(twice < native * 0.5, "folded harmonic: {native} vs {twice}");
}
