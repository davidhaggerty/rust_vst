//! Ring-modulator stage (SpiritBox).
//!
//! Multiplies the input by a locally-generated carrier oscillator. A ring
//! modulator is an *amplitude*-style mixer, so the output spectra are
//! `input_f ± carrier_f` — the metallic, "talking robot" clang. This stage
//! goes beyond the shared `ring_mod_process` (sine-only) by offering four
//! carrier shapes and quadrature stereo width, plus post-ring saturation.
//!
//! The two channels share a frequency but their carriers are phase-offset by
//! `width` (0..PI pairs). Both channels also differ in a subtle way: nothing
//! else — the carrier phase offset alone gives the classic wide, cyclic pan.

use nice_plug::prelude::Enum;
use pedal_shared::{fast_tanh, lerp};

pub const DEFAULT_FREQ_HZ: f32 = 240.0;
pub const DEFAULT_WIDTH: f32 = 0.6;
pub const DEFAULT_DRIVE: f32 = 0.15;

/// Carrier waveform.
#[derive(Enum, Clone, Copy, PartialEq, Eq, Debug)]
pub enum CarrierShape {
    #[id = "sine"]
    Sine,
    #[id = "triangle"]
    Triangle,
    #[id = "square"]
    Square,
    #[id = "saw"]
    Saw,
}

impl CarrierShape {
    /// Render the carrier at a phase in [0, TAU), output in [-1, 1].
    pub fn render(self, phase: f32) -> f32 {
        match self {
            CarrierShape::Sine => phase.sin(),
            CarrierShape::Triangle => {
                let t = phase / std::f32::consts::TAU;
                if t < 0.5 {
                    lerp(-1.0, 1.0, t * 2.0)
                } else {
                    lerp(1.0, -1.0, (t - 0.5) * 2.0)
                }
            }
            CarrierShape::Square => {
                if phase < std::f32::consts::PI {
                    1.0
                } else {
                    -1.0
                }
            }
            CarrierShape::Saw => lerp(-1.0, 1.0, phase / std::f32::consts::TAU),
        }
    }
}

/// Per-channel ring-mod state.
#[derive(Clone, Default)]
pub struct State {
    /// Carrier phase in radians.
    pub phase: f32,
    /// Currently-applied phase offset (radians) so knob moves glide, not jump.
    pub applied_offset: f32,
}

/// Immutable per-sample parameters.
pub struct Params {
    /// Carrier frequency in Hz.
    pub carrier_hz: f32,
    /// Carrier waveform.
    pub shape: CarrierShape,
    /// Ring depth 0..1 (0 = dry, 1 = pure ring).
    pub depth: f32,
    /// Carrier phase offset between channels in radians (0..PI pair).
    pub width: f32,
    /// Post-ring saturation 0..1.
    pub drive: f32,
}

/// Process one sample. `side` is -1.0 for the left channel and +1.0 for the
/// right; the carrier phase is offset by `side * width/2` (quadrature at
/// width = PI).
pub fn process(input: f32, state: &mut State, side: f32, params: &Params, sample_rate: f32) -> f32 {
    let sr = sample_rate.max(1.0);

    // Glide the per-channel phase offset instead of letting it jump.
    let target_offset = side * params.width.clamp(0.0, std::f32::consts::PI) * 0.5;
    let delta = target_offset - state.applied_offset;
    if delta != 0.0 {
        state.phase = (state.phase + delta).rem_euclid(std::f32::consts::TAU);
        state.applied_offset = target_offset;
    }

    state.phase = (state.phase + params.carrier_hz * std::f32::consts::TAU / sr)
        .rem_euclid(std::f32::consts::TAU);
    let carrier = params.shape.render(state.phase);

    // Ring: input * carrier, blended linearly against dry via depth.
    let depth = params.depth.clamp(0.0, 1.0);
    let ring = input * carrier;
    let out = input * (1.0 - depth) + ring * depth;

    // Post-ring saturation (clean at 0).
    if params.drive > 0.001 {
        let gain = 1.0 + params.drive * 3.0;
        lerp(out, fast_tanh(out * gain), params.drive)
    } else {
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn depth_zero_is_dry() {
        let mut state = State::default();
        let input = 0.42;
        let out = process(
            input,
            &mut state,
            1.0,
            &Params {
                carrier_hz: 200.0,
                shape: CarrierShape::Sine,
                depth: 0.0,
                width: 0.0,
                drive: 0.0,
            },
            44_100.0,
        );
        assert!((out - input).abs() < 1e-4, "depth=0 should be dry, got {out}");
    }

    #[test]
    fn carriers_have_correct_dc() {
        // Over a full cycle each shape spends equal time above and below 0
        // (all four are DC-free), so the unweighted average over many cycles
        // trends to 0.
        for shape in
            [CarrierShape::Sine, CarrierShape::Triangle, CarrierShape::Square, CarrierShape::Saw]
        {
            let mut sum = 0.0_f32;
            for i in 0..4410 {
                let phase = i as f32 / 4410.0 * std::f32::consts::TAU;
                sum += shape.render(phase);
            }
            let avg = sum / 4410.0;
            assert!(
                avg.abs() < 0.25,
                "carrier {:?} average over a cycle should be ~0, got {avg}",
                shape
            );
        }
    }

    #[test]
    fn width_offsets_channels() {
        // width=0 => both channels share the carrier (l == r).
        let (mut l, mut r) = (State::default(), State::default());
        for _ in 0..4410 {
            let lo = process(
                1.0,
                &mut l,
                -1.0,
                &Params {
                    carrier_hz: 440.0,
                    shape: CarrierShape::Sine,
                    depth: 1.0,
                    width: 0.0,
                    drive: 0.0,
                },
                44_100.0,
            );
            let ro = process(
                1.0,
                &mut r,
                1.0,
                &Params {
                    carrier_hz: 440.0,
                    shape: CarrierShape::Sine,
                    depth: 1.0,
                    width: 0.0,
                    drive: 0.0,
                },
                44_100.0,
            );
            assert!((lo - ro).abs() < 1e-4, "width=0 should be identical channels: L={lo} R={ro}");
        }

        // width=PI => the carriers are 180° apart, so l + r == 0 everywhere.
        let (mut l, mut r) = (State::default(), State::default());
        for _ in 0..4410 {
            let lo = process(
                1.0,
                &mut l,
                -1.0,
                &Params {
                    carrier_hz: 440.0,
                    shape: CarrierShape::Sine,
                    depth: 1.0,
                    width: std::f32::consts::PI,
                    drive: 0.0,
                },
                44_100.0,
            );
            let ro = process(
                1.0,
                &mut r,
                1.0,
                &Params {
                    carrier_hz: 440.0,
                    shape: CarrierShape::Sine,
                    depth: 1.0,
                    width: std::f32::consts::PI,
                    drive: 0.0,
                },
                44_100.0,
            );
            assert!((lo + ro).abs() < 1e-3, "width=PI should be anti-phase: L={lo} R={ro}");
        }
    }
}
