//! Dual independent delay stage.
//!
//! Two separate delay lines — one per channel — each with its own time, so
//! the left and right sides echo at different rhythms (the classic studio
//! "dual delay" trick). Feedback and tone are shared, and the wet paths
//! blend with the dry.

use pedal_shared::{one_pole_lp, rate_samples_pow2, read_ring};

pub const BUFFER_SIZE: usize = 131_072; // power of two

/// One delay line.
#[derive(Clone)]
pub struct Line {
    pub buffer: Vec<f32>,
    pub write_idx: usize,
    pub tone_state: f32,
    pub fb_tap: f32,
}

impl Default for Line {
    fn default() -> Self {
        Self { buffer: vec![0.0; BUFFER_SIZE], write_idx: 0, tone_state: 0.0, fb_tap: 0.0 }
    }
}

/// The dual pair.
#[derive(Clone, Default)]
pub struct State {
    pub left: Line,
    pub right: Line,
}

impl State {
    /// State for `sample_rate`; both lines are sized in time, so the delay
    /// range does not halve at 96 kHz.
    pub fn new(sample_rate: f32) -> Self {
        let cap = rate_samples_pow2(BUFFER_SIZE, sample_rate);
        let line = || Line { buffer: vec![0.0; cap], write_idx: 0, tone_state: 0.0, fb_tap: 0.0 };
        Self { left: line(), right: line() }
    }

    pub fn clear(&mut self) {
        for line in [&mut self.left, &mut self.right] {
            line.buffer.fill(0.0);
            line.write_idx = 0;
            line.tone_state = 0.0;
            line.fb_tap = 0.0;
        }
    }
}

/// Immutable per-sample parameters.
pub struct Params {
    /// Left delay time in ms.
    pub time_l_ms: f32,
    /// Right delay time in ms.
    pub time_r_ms: f32,
    /// Shared feedback 0..0.9.
    pub feedback: f32,
    /// Shared tone 0..1.
    pub tone: f32,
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
    let fb = params.feedback.clamp(0.0, 0.9);
    let cutoff = 300.0 + params.tone * 9_000.0;

    let out_l = line_process(&mut state.left, l_in, params.time_l_ms, fb, cutoff, sr);
    let out_r = line_process(&mut state.right, r_in, params.time_r_ms, fb, cutoff, sr);
    (out_l, out_r)
}

/// Process one line: write, read at `time`, tone the feedback.
fn line_process(line: &mut Line, input: f32, time_ms: f32, fb: f32, cutoff: f32, sr: f32) -> f32 {
    let capacity = line.buffer.len();
    let delay = (time_ms * sr / 1000.0).clamp(1.0, (capacity as f32 * 0.5).max(1.0));

    line.buffer[line.write_idx] = input + line.fb_tap * fb;
    line.write_idx = (line.write_idx + 1) & (capacity - 1);

    let read_pos = line.write_idx as f32 - delay;
    let wet = read_ring(&line.buffer, read_pos);

    line.tone_state = one_pole_lp(wet, line.tone_state, cutoff, sr);
    line.fb_tap = line.tone_state;
    line.tone_state
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(l: f32, r: f32, fb: f32, tone: f32) -> Params {
        Params { time_l_ms: l, time_r_ms: r, feedback: fb, tone }
    }

    #[test]
    fn channels_echo_at_their_own_times() {
        let sr = 44_100.0;
        let mut state = State::default();
        let l_time = (280.0 * sr / 1000.0) as usize;
        let r_time = (420.0 * sr / 1000.0) as usize;
        let n = r_time + 2000;

        let mut l_peak_at = 0;
        let mut r_peak_at = 0;
        let mut l_peak = 0.0_f32;
        let mut r_peak = 0.0_f32;
        for i in 0..n {
            let input = if i == 0 { 1.0 } else { 0.0 };
            let (l, r) = process(input, input, &mut state, &params(280.0, 420.0, 0.4, 1.0), sr);
            if l.abs() > l_peak {
                l_peak = l.abs();
                l_peak_at = i;
            }
            if r.abs() > r_peak {
                r_peak = r.abs();
                r_peak_at = i;
            }
        }
        assert!(
            ((l_peak_at as isize - l_time as isize).abs() as f32 / l_time as f32) < 0.05,
            "left echo at ~{l_time}, got {l_peak_at}"
        );
        assert!(
            ((r_peak_at as isize - r_time as isize).abs() as f32 / r_time as f32) < 0.05,
            "right echo at ~{r_time}, got {r_peak_at}"
        );
        assert!(r_peak_at > l_peak_at, "the right echo should come later");
    }

    #[test]
    fn silence_stays_silent() {
        let mut state = State::default();
        for _ in 0..4410 {
            let (l, r) = process(0.0, 0.0, &mut state, &params(280.0, 420.0, 0.4, 0.5), 44_100.0);
            assert!(l.abs() < 1e-6 && r.abs() < 1e-6, "silence in, silence out");
        }
    }
}
