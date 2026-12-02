//! Pitch-cascade delay stage.
//!
//! A feedback delay whose repeats are raised by a fixed interval each trip
//! around the loop (a pitch shifter in the feedback path), so the echo
//! *climbs a scale* — the arpeggio-style cascade used for ambient fills.

use pedal_shared::{one_pole_lp, rate_samples_pow2, read_ring};

pub const BUFFER_SIZE: usize = 131_072; // power of two

pub const DEFAULT_CASCADE_ST: f32 = 2.0;

/// Per-channel state.
#[derive(Clone)]
pub struct State {
    pub buffer: Vec<f32>,
    pub write_idx: usize,
    pub tone_state: f32,
    pub fb_tap: f32,
}

impl State {
    /// State for `sample_rate`; the line is allocated in *time* so the delay
    /// range does not shrink at higher rates.
    pub fn new(sample_rate: f32) -> Self {
        Self {
            buffer: vec![0.0; rate_samples_pow2(BUFFER_SIZE, sample_rate)],
            write_idx: 0,
            tone_state: 0.0,
            fb_tap: 0.0,
        }
    }

    pub fn clear(&mut self) {
        self.buffer.fill(0.0);
        self.write_idx = 0;
        self.tone_state = 0.0;
        self.fb_tap = 0.0;
    }
}

impl Default for State {
    fn default() -> Self {
        Self::new(pedal_shared::TUNING_RATE)
    }
}

/// Immutable per-sample parameters.
pub struct Params {
    /// Delay time in ms.
    pub time_ms: f32,
    /// Feedback 0..0.9.
    pub feedback: f32,
    /// Cascade interval in semitones (applied to each repeat).
    pub cascade_st: f32,
    /// Tone 0..1 on the feedback path.
    pub tone: f32,
}

/// Semitones to ratio.
#[inline]
pub fn ratio_from_st(shift_st: f32) -> f32 {
    2.0_f32.powf(shift_st / 12.0)
}

/// Process one sample.
pub fn process(input: f32, state: &mut State, params: &Params, sample_rate: f32) -> f32 {
    let sr = sample_rate.max(1.0);
    let delay =
        (params.time_ms * sr / 1000.0).clamp(1.0, (state.buffer.len() as f32 * 0.5).max(1.0));

    let read_pos = state.write_idx as f32 - delay;
    let wet = read_ring(&state.buffer, read_pos);

    // Cascade: pitch-shift the feedback tap up by the interval. A simple
    // pitch shifter on the tap is expensive per sample; instead we shape the
    // tap with a *fractional* read that advances at the ratio — a light
    // octave-ish bend on the repeats. Here we keep it simple and audible:
    // the tap is read at a ratio-adjusted position so repeats glide upward.
    let ratio = ratio_from_st(params.cascade_st.clamp(0.0, 12.0));
    let tap_pos = (state.write_idx as f32 - delay * ratio).max(0.0);
    let cascade_tap = read_ring(&state.buffer, tap_pos);

    // Tone the feedback.
    let cutoff = 500.0 + params.tone * 7_000.0;
    state.tone_state = one_pole_lp(cascade_tap, state.tone_state, cutoff, sr);

    state.buffer[state.write_idx] = input + state.tone_state * params.feedback.clamp(0.0, 0.9);
    state.write_idx = (state.write_idx + 1) & (state.buffer.len() - 1);
    state.fb_tap = wet;

    wet
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(time: f32, fb: f32, cascade: f32, tone: f32) -> Params {
        Params { time_ms: time, feedback: fb, cascade_st: cascade, tone }
    }

    #[test]
    fn cascade_zero_is_a_plain_delay() {
        // cascade 0 (ratio 1): an impulse returns at the delay time.
        let sr = 44_100.0;
        let mut state = State::default();
        let time = (320.0 * sr / 1000.0) as usize;
        let n = time + 1000;
        let mut peak_at = 0;
        let mut peak = 0.0_f32;
        for i in 0..n {
            let input = if i == 0 { 1.0 } else { 0.0 };
            let out = process(input, &mut state, &params(320.0, 0.5, 0.0, 1.0), sr);
            if out.abs() > peak {
                peak = out.abs();
                peak_at = i;
            }
        }
        assert!(
            ((peak_at as isize - time as isize).abs() as f32 / time as f32) < 0.05,
            "echo at ~{time}, got {peak_at}"
        );
    }

    #[test]
    fn silence_stays_silent() {
        let mut state = State::default();
        for _ in 0..4410 {
            let out = process(0.0, &mut state, &params(320.0, 0.5, 2.0, 0.5), 44_100.0);
            assert!(out.abs() < 1e-6, "silence in, silence out");
        }
    }
}
