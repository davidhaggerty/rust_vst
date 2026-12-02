//! Auto-pan stage.
//!
//! A slow LFO drives a pan law (equal-power cosine/sine gains) so the signal
//! sways across the stereo field. `depth` limits how far from center the pan
//! travels, `shape` picks the LFO waveform, and the two channels are derived
//! from one shared LFO (the pan position is mono).

use nice_plug::prelude::Enum;
use pedal_shared::{lfo_process, LfoParams, LfoShape, LfoState};

/// LFO waveform for the pan.
#[derive(Enum, Clone, Copy, PartialEq, Eq, Debug)]
pub enum PanShape {
    #[id = "sine"]
    Sine,
    #[id = "triangle"]
    Triangle,
    #[id = "samp-hold"]
    SampleHold,
}

impl PanShape {
    fn to_lfo(self) -> LfoShape {
        match self {
            PanShape::Sine => LfoShape::Sine,
            PanShape::Triangle => LfoShape::Triangle,
            PanShape::SampleHold => LfoShape::SampleAndHold,
        }
    }
}

/// Shared pan state (one LFO drives both channels).
#[derive(Clone, Default)]
pub struct State {
    pub lfo: LfoState,
}

/// Immutable per-sample parameters.
pub struct Params {
    /// Pan rate in Hz (full L-R-L cycle).
    pub rate_hz: f32,
    /// Pan depth 0..1 (0 = centered, 1 = full L<->R).
    pub depth: f32,
    /// LFO waveform.
    pub shape: PanShape,
}

/// Process one sample, returning `(left, right)`.
pub fn process(input: f32, state: &mut State, params: &Params, sample_rate: f32) -> (f32, f32) {
    let sr = sample_rate.max(1.0);

    let lfo = lfo_process(
        &mut state.lfo,
        &LfoParams {
            rate_hz: params.rate_hz,
            shape: params.shape.to_lfo(),
            free_run: true,
            smooth_time_s: 0.05,
        },
        sr,
    );

    // Equal-power pan: the angle sweeps [pi/4 - d*pi/4, pi/4 + d*pi/4], so
    // the center position (lfo = 0) always gives cos = sin = 0.707 and the
    // total power stays constant at every depth.
    let depth = params.depth.clamp(0.0, 1.0);
    let angle = std::f32::consts::FRAC_PI_4 * (1.0 + lfo * depth);
    let gl = angle.cos();
    let gr = angle.sin();

    (input * gl, input * gr)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(rate: f32, depth: f32, shape: PanShape) -> Params {
        Params { rate_hz: rate, depth, shape }
    }

    #[test]
    fn depth_zero_is_center() {
        // depth 0 => angle 0 => L and R both get input * cos(0) = input.
        let mut state = State::default();
        let (l, r) = process(0.5, &mut state, &params(0.4, 0.0, PanShape::Sine), 44_100.0);
        let center = 0.5 * std::f32::consts::FRAC_PI_4.cos(); // 0.354
        assert!((l - center).abs() < 1e-5 && (r - center).abs() < 1e-5, "center pan, got {l} {r}");
    }

    #[test]
    fn full_depth_sways_side_to_side() {
        // With depth 1 the pan must alternate: at some sample L dominates,
        // later R dominates (the sum of powers stays ~constant).
        let sr = 44_100.0;
        let mut state = State::default();
        // 2.5 s at 0.4 Hz = one full LFO cycle, so the sine hits both -1 and +1.
        let n = (2.5 * sr) as usize;
        let mut max_l = 0.0_f32;
        let mut max_r = 0.0_f32;
        let mut power_ok = true;
        for _ in 0..n {
            let (l, r) = process(1.0, &mut state, &params(0.4, 1.0, PanShape::Sine), sr);
            max_l = max_l.max(l);
            max_r = max_r.max(r);
            let p = l * l + r * r;
            if (p - 1.0).abs() > 0.05 {
                power_ok = false;
            }
        }
        assert!(max_l > 0.85, "should reach near-full left, got {max_l}");
        assert!(max_r > 0.85, "should reach near-full right, got {max_r}");
        assert!(power_ok, "equal-power pan should keep L^2+R^2 ~ 1");
    }
}
