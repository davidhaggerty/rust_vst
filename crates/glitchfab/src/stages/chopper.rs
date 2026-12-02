//! Pattern-gate / stutter stage.
//!
//! A 16-step gate sequence chops the signal into rhythmic slices. Four
//! patterns ship (straight 50%, dotted, swing, random); the `rate` knob sets
//! how fast the 16 steps cycle, and the on-steps pass the signal at `depth`
//! (off-steps mute it). The step gain slews with a fast attack so chops are
//! tight without clicking.

use nice_plug::prelude::Enum;

pub const NUM_STEPS: usize = 16;

/// Gate pattern selector.
#[derive(Enum, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pattern {
    #[id = "straight"]
    Straight,
    #[id = "dotted"]
    Dotted,
    #[id = "swing"]
    Swing,
    #[id = "random"]
    Random,
}

impl Pattern {
    /// The 16-step on/off mask for this pattern.
    pub fn steps(self) -> [bool; NUM_STEPS] {
        let mut s = [false; NUM_STEPS];
        match self {
            Pattern::Straight => {
                for (i, step) in s.iter_mut().enumerate() {
                    *step = i % 2 == 0;
                }
            }
            Pattern::Dotted => {
                for (i, step) in s.iter_mut().enumerate() {
                    *step = i % 4 != 3; // 3-on, 1-off (dotted eighths)
                }
            }
            Pattern::Swing => {
                for (i, step) in s.iter_mut().enumerate() {
                    *step = matches!(i % 4, 0 | 1 | 3);
                }
            }
            Pattern::Random => {
                // Deterministic LCG noise mask (stable across runs).
                let mut x = 0x2F6E2B1_u32;
                for step in &mut s {
                    x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    *step = (x >> 29) & 1 == 1;
                }
            }
        }
        s
    }
}

/// Per-channel state.
#[derive(Clone, Default)]
pub struct State {
    /// Step position (fractional, advances at `rate * 16` steps/sec).
    pub pos: f32,
    /// Smoothed gate gain.
    pub gain: f32,
}

/// Immutable per-sample parameters.
pub struct Params {
    /// Pattern cycles per second (16 steps per cycle).
    pub rate_hz: f32,
    /// Depth 0..1 (0 = always open, 1 = full chop).
    pub depth: f32,
    /// Pattern selector.
    pub pattern: Pattern,
}

/// Which step is currently active (for the UI cursor).
pub fn current_step(pos: f32) -> usize {
    (pos.floor() as usize) % NUM_STEPS
}

/// Process one sample.
pub fn process(input: f32, state: &mut State, params: &Params, sample_rate: f32) -> f32 {
    let sr = sample_rate.max(1.0);

    // Advance the step position: 16 steps per cycle at `rate_hz`.
    state.pos += params.rate_hz.max(0.01) * 16.0 / sr;
    if state.pos >= NUM_STEPS as f32 {
        state.pos -= NUM_STEPS as f32;
    }

    let step = current_step(state.pos);
    let on = params.pattern.steps()[step];
    let depth = params.depth.clamp(0.0, 1.0);
    let target = if on { 1.0 } else { 1.0 - depth };

    // Fast slew (~2 ms) so chops are tight but click-free.
    let alpha = (-1.0 / (sr * 0.002)).exp();
    state.gain += (target - state.gain) * (1.0 - alpha);

    input * state.gain
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn straight_pattern_chops_half_the_samples() {
        // Straight 50% at depth 1: over a whole number of cycles, roughly
        // half the output should be ~0 and the other half ~input.
        let sr = 44_100.0;
        let mut state = State::default();
        let n = 4 * sr as usize;
        let mut muted = 0_usize;
        let mut passed = 0_usize;
        let mut counted = 0_usize;
        for _ in 0..n {
            let input = 0.5;
            let out = process(
                input,
                &mut state,
                &Params { rate_hz: 1.5, depth: 1.0, pattern: Pattern::Straight },
                sr,
            );
            // Only count samples in the settled middle half of each step, so
            // the ~400-sample slew at the transitions is excluded.
            let in_step = state.pos.fract();
            if in_step > 0.25 && in_step < 0.75 {
                counted += 1;
                if out.abs() < 0.01 {
                    muted += 1;
                } else if out.abs() > 0.4 {
                    passed += 1;
                }
            }
        }
        // In the settled middle of each step the gain is either ~0 (off) or
        // ~1 (on), so essentially every counted sample is clean.
        assert!(
            counted > 0 && muted + passed > counted - counted / 200,
            "settled samples should be cleanly on or off: {muted} + {passed} of {counted}"
        );
        assert!(
            (muted as f32 - passed as f32).abs() < counted as f32 * 0.05,
            "50%% pattern should chop ~half: muted {muted} vs passed {passed}"
        );
    }

    #[test]
    fn depth_zero_is_passthrough() {
        let sr = 44_100.0;
        let mut state = State::default();
        // Warm up the slew from the initial gain of 0 first.
        for _ in 0..4410 {
            process(
                0.3,
                &mut state,
                &Params { rate_hz: 2.0, depth: 0.0, pattern: Pattern::Swing },
                sr,
            );
        }
        for _ in 0..4410 {
            let input = 0.3;
            let out = process(
                input,
                &mut state,
                &Params { rate_hz: 2.0, depth: 0.0, pattern: Pattern::Swing },
                sr,
            );
            assert!((out - input).abs() < 1e-3, "depth 0 must pass through");
        }
    }
}
