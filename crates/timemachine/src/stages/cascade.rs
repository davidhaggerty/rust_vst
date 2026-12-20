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
    tap_delay: f32,
}

impl State {
    /// State for `sample_rate`; the line is allocated in *time* so the delay
    /// range does not shrink at higher rates.
    pub fn new(sample_rate: f32) -> Self {
        Self {
            buffer: vec![0.0; rate_samples_pow2(BUFFER_SIZE, sample_rate)],
            write_idx: 0,
            tone_state: 0.0,
            tap_delay: 0.0,
        }
    }

    pub fn clear(&mut self) {
        self.buffer.fill(0.0);
        self.write_idx = 0;
        self.tone_state = 0.0;
        self.tap_delay = 0.0;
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

    // Sweep two taps behind the main read head. Decreasing their delay by
    // ratio - 1 each frame plays the feedback at ratio times the input speed.
    // Crossfade opposite phases so neither tap is audible when it wraps.
    let shift = params.cascade_st.clamp(0.0, 12.0);
    let span = (0.040 * sr).max(4.0);
    let shifted = pedal_shared::read_windowed_pair(
        &state.buffer,
        read_pos,
        &mut state.tap_delay,
        span,
        ratio_from_st(shift),
    );
    // Ease back to a plain delay at unison, even after automating the interval.
    let cascade_tap = pedal_shared::lerp(wet, shifted, (shift * 10.0).min(1.0));

    // Tone the feedback.
    let cutoff = 500.0 + params.tone * 7_000.0;
    state.tone_state = one_pole_lp(cascade_tap, state.tone_state, cutoff, sr);

    state.buffer[state.write_idx] = input + state.tone_state * params.feedback.clamp(0.0, 0.9);
    state.write_idx = (state.write_idx + 1) & (state.buffer.len() - 1);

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
    fn feedback_wraps_without_holding_the_first_sample() {
        let mut state = State::default();
        let p = params(50.0, 0.7, 0.0, 1.0);
        for i in 0..4800 {
            let y = process(if i == 0 { 1.0 } else { 0.0 }, &mut state, &p, 48000.0);
            assert_eq!(y, if i == 2400 { 1.0 } else { 0.0 });
        }
    }

    #[test]
    fn octave_shifts_second_echo_across_ring_wrap() {
        for sr in [44100, 48000, 96000] {
            let mut state = State::new(sr as f32);
            state.write_idx = state.buffer.len() - sr / 10;
            let p = params(200.0, 0.7, 12.0, 1.0);
            let mut crossings = 0;
            let mut prev = 0.0;
            for i in 0..sr * 55 / 100 {
                let x = if i < sr / 6 {
                    (std::f32::consts::TAU * 500.0 * i as f32 / sr as f32).sin()
                } else {
                    0.0
                };
                let y = process(x, &mut state, &p, sr as f32);
                if i >= sr * 45 / 100 && prev <= 0.0 && y > 0.0 {
                    crossings += 1;
                }
                prev = y;
            }
            assert!((99..=101).contains(&crossings), "{sr}: {crossings}");
        }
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
