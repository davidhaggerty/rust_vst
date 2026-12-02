//! Multi-head tape echo stage (RE-201 school).
//!
//! One delay line (the tape) is read by three heads at 1/4, 1/2 and 3/4 of
//! the delay time, each with its own mix. The third head's output feeds back
//! into the tape (damped by `tone`), so repeats space themselves at the full
//! delay time like a real tape loop. All reads are interpolated via the
//! shared ring helper.

use pedal_shared::{one_pole_lp, rate_samples_pow2, read_ring};

pub const MAX_DELAY_SAMPLES: usize = 131_072; // power of two (required by read_ring); ~3 s at 44.1 kHz
pub const NUM_HEADS: usize = 3;

pub const DEFAULT_HEAD1: f32 = 0.5;
pub const DEFAULT_HEAD2: f32 = 0.4;
pub const DEFAULT_HEAD3: f32 = 0.35;

/// Per-channel tape state.
#[derive(Clone)]
pub struct State {
    pub buffer: Vec<f32>,
    pub write_idx: usize,
    /// Tone filter on the feedback path.
    pub fb_filter: f32,
    /// Tone filter on the summed wet path.
    pub wet_filter: f32,
}

impl State {
    /// State for `sample_rate`; the tape loop is a duration, so the ring grows
    /// with the rate instead of halving the head spacing.
    pub fn new(sample_rate: f32) -> Self {
        Self {
            buffer: vec![0.0; rate_samples_pow2(MAX_DELAY_SAMPLES, sample_rate)],
            write_idx: 0,
            fb_filter: 0.0,
            wet_filter: 0.0,
        }
    }

    pub fn clear(&mut self) {
        self.buffer.fill(0.0);
        self.write_idx = 0;
        self.fb_filter = 0.0;
        self.wet_filter = 0.0;
    }
}

impl Default for State {
    fn default() -> Self {
        Self::new(pedal_shared::TUNING_RATE)
    }
}

/// Immutable per-sample parameters.
pub struct Params {
    /// Delay time in ms (defines head positions at 1/4, 1/2, 3/4).
    pub time_ms: f32,
    /// Per-head mixes 0..1.
    pub head_mix: [f32; NUM_HEADS],
    /// Head-3 feedback 0..0.9.
    pub feedback: f32,
    /// Tone 0..1 (darker at 0).
    pub tone: f32,
}

/// Process one sample.
pub fn process(input: f32, state: &mut State, params: &Params, sample_rate: f32) -> f32 {
    let sr = sample_rate.max(1.0);
    let time = (params.time_ms * sr / 1000.0)
        .clamp(4.0, (state.buffer.len() as f32 * 0.75 - 1.0).max(4.0));

    let cutoff = 200.0 + params.tone * 13_000.0;
    let w = state.write_idx as f32;

    // Read the three heads (interpolated).
    let mut wet = 0.0_f32;
    for (i, &mix) in params.head_mix.iter().enumerate() {
        let head_delay = time * (i as f32 + 1.0) / 4.0; // /4, /2, 3/4
        let tap = read_ring(&state.buffer, w - head_delay);
        wet += tap * mix.clamp(0.0, 1.0);
    }

    // Feedback: the third head's tap returns to the tape, toned.
    let tap3 = read_ring(&state.buffer, w - time);
    state.fb_filter = one_pole_lp(tap3, state.fb_filter, cutoff, sr);
    state.buffer[state.write_idx] = input + state.fb_filter * params.feedback.clamp(0.0, 0.9);
    state.write_idx = (state.write_idx + 1) % state.buffer.len();

    // Tone the summed wet too (the tape's high-end rolloff).
    state.wet_filter = one_pole_lp(wet, state.wet_filter, cutoff, sr);
    state.wet_filter
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(time: f32, heads: [f32; 3], fb: f32, tone: f32) -> Params {
        Params { time_ms: time, head_mix: heads, feedback: fb, tone }
    }

    fn run_impulse(sr: f32, p: &Params, n: usize) -> Vec<f32> {
        let mut state = State::default();
        let mut out = vec![0.0_f32; n];
        for (i, sample) in out.iter_mut().enumerate() {
            let input = if i == 0 { 1.0 } else { 0.0 };
            *sample = process(input, &mut state, p, sr);
        }
        out
    }

    fn peak_at(out: &[f32], from: usize, to: usize) -> usize {
        let mut best = from;
        let mut best_v = -1.0_f32;
        for (i, &s) in out.iter().enumerate().take(to).skip(from) {
            if s.abs() > best_v {
                best_v = s.abs();
                best = i;
            }
        }
        best
    }

    #[test]
    fn head_one_taps_at_quarter_time() {
        let sr = 44_100.0;
        let time = (420.0 * sr / 1000.0) as usize; // 18522
        let out = run_impulse(sr, &params(420.0, [1.0, 0.0, 0.0], 0.0, 1.0), time + 2000);
        let peak = peak_at(&out, 0, out.len());
        let expected = time / 4; // 4630
        assert!(
            ((peak as isize - expected as isize).abs() as f32 / expected as f32) < 0.05,
            "head 1 should tap at ~{expected}, got {peak}"
        );
    }

    #[test]
    fn feedback_repeats_echoes() {
        // Head 3 + feedback: echoes repeat at the full delay time (the third
        // head is at 3/4 time, so echoes arrive at 3/4, 3/4+3/4, ... — at
        // least two clear peaks must exist).
        let sr = 44_100.0;
        let time = (420.0 * sr / 1000.0) as usize;
        let n = time * 2 + 2000;
        let out = run_impulse(sr, &params(420.0, [0.0, 0.0, 1.0], 0.8, 1.0), n);
        let p1 = peak_at(&out, 0, out.len());
        let p2 = peak_at(&out, p1 + 100, out.len());
        assert!(p2 > p1 + time / 2, "feedback should produce later echoes: p1 {p1}, p2 {p2}");
    }
}
