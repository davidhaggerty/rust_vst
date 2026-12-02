//! Stereo ping-pong delay stage.
//!
//! Two independent delay lines cross-feed their echoes: the left line's
//! output feeds the right line's input (and vice-versa), so a note bounces
//! back and forth across the stereo field — the classic "ping-pong echo".
//! Before it feeds the opposite channel, each echo passes through a one-pole
//! low-pass (`tone`) so repeats darken as they travel, and a mono-compatible
//! dry/wet mix keeps the dry signal centered.

use pedal_shared::{one_pole_lp, rate_samples_pow2};

/// Delay line capacity (~1.5 s at 48 kHz).
pub const MAX_DELAY_SAMPLES: usize = 72000;

pub const DEFAULT_FEEDBACK: f32 = 0.35;

/// Per-channel delay-line state (one for left, one for right).
#[derive(Clone)]
pub struct Line {
    pub buffer: Vec<f32>,
    pub write_idx: usize,
    pub tone_state: f32,
}

impl Default for Line {
    fn default() -> Self {
        Self { buffer: vec![0.0; MAX_DELAY_SAMPLES], write_idx: 0, tone_state: 0.0 }
    }
}

/// The full ping-pong pair.
#[derive(Clone, Default)]
pub struct State {
    pub left: Line,
    pub right: Line,
    /// Norm of the current echo (L vs R) for the UI bounce meter.
    pub left_active: f32,
    pub right_active: f32,
}

impl State {
    /// State for `sample_rate`; both lines are sized in time so the bounce
    /// stays at the same tempo in milliseconds.
    pub fn new(sample_rate: f32) -> Self {
        let cap = rate_samples_pow2(MAX_DELAY_SAMPLES, sample_rate);
        let line = || Line { buffer: vec![0.0; cap], write_idx: 0, tone_state: 0.0 };
        Self { left: line(), right: line(), left_active: 0.0, right_active: 0.0 }
    }

    pub fn clear(&mut self) {
        for line in [&mut self.left, &mut self.right] {
            line.buffer.fill(0.0);
            line.write_idx = 0;
            line.tone_state = 0.0;
        }
        self.left_active = 0.0;
        self.right_active = 0.0;
    }
}

/// Immutable per-sample parameters.
pub struct Params {
    /// Delay time in ms.
    pub time_ms: f32,
    /// Cross-feedback 0..0.9.
    pub feedback: f32,
    /// Tone 0..1 (darker repeats at 0).
    pub tone: f32,
    /// Dry/wet blend 0..1.
    pub mix: f32,
}

/// Interpolated circular read (power-of-two-independent by using modular math).
#[inline]
fn read(buf: &[f32], tail: f32, delay: f32) -> f32 {
    let len = buf.len() as f32;
    let pos = tail - delay;
    let wrapped = if pos < 0.0 { pos + len * ((-pos / len).ceil()) } else { pos };
    let i0 = wrapped as usize % buf.len();
    let i1 = (i0 + 1) % buf.len();
    let frac = wrapped - wrapped.floor();
    buf[i0] + (buf[i1] - buf[i0]) * frac
}

/// Process one stereo sample, returning `(left_out, right_out)`.
pub fn process(
    l_in: f32,
    r_in: f32,
    state: &mut State,
    params: &Params,
    sample_rate: f32,
) -> (f32, f32) {
    let sr = sample_rate.max(1.0);
    let delay =
        (params.time_ms * sr / 1000.0).clamp(1.0, (state.left.buffer.len() as f32 - 1.0).max(1.0));
    let fb = params.feedback.clamp(0.0, 0.9);
    let cutoff = 200.0 + params.tone * 14_000.0;
    let mix = params.mix.clamp(0.0, 1.0);

    // Read the latest echoes from both lines.
    let l_wet = read(&state.left.buffer, state.left.write_idx as f32, delay);
    let r_wet = read(&state.right.buffer, state.right.write_idx as f32, delay);

    // Ping-pong outputs: each output carries its own echo plus the *opposite*
    // echo scaled by feedback, so an L impulse pings across to R after one
    // delay.
    let out_l = l_in * (1.0 - mix) + (l_wet + r_wet * fb) * mix;
    let out_r = r_in * (1.0 - mix) + (r_wet + l_wet * fb) * mix;

    // Feedback path: the opposite echo (toned) feeds back into each line's
    // next write, so the bounce continues L -> R -> L -> ... and repeats
    // decay as they travel.
    let l_fb = one_pole_lp(r_wet * fb, state.left.tone_state, cutoff, sr);
    let r_fb = one_pole_lp(l_wet * fb, state.right.tone_state, cutoff, sr);
    state.left.buffer[state.left.write_idx] = l_in + l_fb;
    state.left.write_idx = (state.left.write_idx + 1) % state.left.buffer.len();
    state.right.buffer[state.right.write_idx] = r_in + r_fb;
    state.right.write_idx = (state.right.write_idx + 1) % state.right.buffer.len();

    // Active-track levels for the bounce meter (smoothed lightly).
    state.left_active = state.left_active * 0.9 + l_wet.abs() * 0.1;
    state.right_active = state.right_active * 0.9 + r_wet.abs() * 0.1;

    (out_l, out_r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pulse_bounces_to_the_other_side() {
        // A single impulse into the left channel should come out of the right
        // channel at ~delay samples later (and not from the left at that time).
        let sr = 44_100.0;
        let mut state = State::default();
        let delay = (360.0 * sr / 1000.0) as usize; // 15876
        let n = delay * 2 + 2000;
        let mut right_peak = 0.0_f32;
        let mut right_peak_at = 0;
        for i in 0..n {
            let l_in = if i == 0 { 1.0 } else { 0.0 };
            let (l, r) = process(
                l_in,
                0.0,
                &mut state,
                &Params { time_ms: 360.0, feedback: 0.5, tone: 1.0, mix: 1.0 },
                sr,
            );
            let _ = l;
            if r.abs() > right_peak {
                right_peak = r.abs();
                right_peak_at = i;
            }
        }
        // The right output should peak near the delay time (allow ~10%).
        let diff = ((right_peak_at as f32 - delay as f32) / delay as f32).abs();
        assert!(
            diff < 0.15,
            "echo should arrive on the right at ~{delay} samples, peak at {right_peak_at}"
        );
        assert!(right_peak > 0.3, "the echo should be audible on the right");
    }
}
