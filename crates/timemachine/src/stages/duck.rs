//! Ducking delay stage.
//!
//! A feedback delay whose wet gain is *ducked* by the input envelope: while
//! you play, the echoes sit underneath; when you stop, they rise back up.
//! The classic "ducking delay" used for clean rhythmic echo beds.

use pedal_shared::{one_pole_lp, rate_samples_pow2, read_ring, EnvelopeFollower};

pub const BUFFER_SIZE: usize = 131_072; // power of two

pub const DEFAULT_DUCK: f32 = 0.6;

/// Per-channel state.
#[derive(Clone)]
pub struct State {
    pub buffer: Vec<f32>,
    pub write_idx: usize,
    pub env: EnvelopeFollower,
    pub tone_state: f32,
    pub fb_tap: f32,
    last_sr: f32,
}

impl State {
    /// State for `sample_rate`; the line is allocated in *time* so the delay
    /// range does not shrink at higher rates.
    pub fn new(sample_rate: f32) -> Self {
        Self {
            buffer: vec![0.0; rate_samples_pow2(BUFFER_SIZE, sample_rate)],
            write_idx: 0,
            env: EnvelopeFollower::new(20.0, 300.0, pedal_shared::EnvFollowerMode::Peak, 44_100.0),
            tone_state: 0.0,
            fb_tap: 0.0,
            last_sr: 0.0,
        }
    }

    pub fn clear(&mut self) {
        self.buffer.fill(0.0);
        self.write_idx = 0;
        self.tone_state = 0.0;
        self.fb_tap = 0.0;
        self.last_sr = 0.0;
        self.env.reset();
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
    /// Duck amount 0..1 (how far the wet dips while playing).
    pub duck: f32,
    /// Tone 0..1 on the feedback path.
    pub tone: f32,
}

/// Process one sample.
pub fn process(input: f32, state: &mut State, params: &Params, sample_rate: f32) -> f32 {
    let sr = sample_rate.max(1.0);

    if (sr - state.last_sr).abs() > 0.5 {
        state.env.set_sample_rate(sr);
        state.last_sr = sr;
    }

    // Duck gain: 1 while silent, (1 - duck) while playing hard.
    let env = state.env.process(input.abs());
    let duck_gain = 1.0 - params.duck.clamp(0.0, 1.0) * env.min(1.0);

    let delay =
        (params.time_ms * sr / 1000.0).clamp(1.0, (state.buffer.len() as f32 * 0.5).max(1.0));
    let read_pos = state.write_idx as f32 - delay;
    let wet = read_ring(&state.buffer, read_pos);

    // Tone the feedback.
    let cutoff = 500.0 + params.tone * 7_000.0;
    state.tone_state = one_pole_lp(state.fb_tap, state.tone_state, cutoff, sr);

    state.buffer[state.write_idx] = input + state.tone_state * params.feedback.clamp(0.0, 0.9);
    state.write_idx = (state.write_idx + 1) & (state.buffer.len() - 1);
    state.fb_tap = wet;

    wet * duck_gain
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(time: f32, fb: f32, duck: f32, tone: f32) -> Params {
        Params { time_ms: time, feedback: fb, duck, tone }
    }

    #[test]
    fn playing_ducks_the_echo() {
        // With the same input, more duck means a quieter wet: duck 1.0 must
        // pull the wet well below duck 0.0.
        let sr = 44_100.0;
        let run = |duck: f32| {
            let mut state = State::default();
            let n = (0.4 * sr) as usize;
            let mut peak = 0.0_f32;
            for i in 0..n {
                let input = 0.5 * (std::f32::consts::TAU * 300.0 * i as f32 / sr).sin();
                let out = process(input, &mut state, &params(100.0, 0.5, duck, 1.0), sr);
                peak = peak.max(out.abs());
            }
            peak
        };
        let full = run(0.0);
        let ducked = run(1.0);
        assert!(ducked < full * 0.7, "ducking should pull the wet down: {ducked} vs {full}");
    }

    #[test]
    fn zero_duck_is_a_plain_delay() {
        // duck 0: an impulse returns at the delay time.
        let sr = 44_100.0;
        let mut state = State::default();
        let time = (100.0 * sr / 1000.0) as usize;
        let n = time + 1000;
        let mut peak_at = 0;
        let mut peak = 0.0_f32;
        for i in 0..n {
            let input = if i == 0 { 1.0 } else { 0.0 };
            let out = process(input, &mut state, &params(100.0, 0.5, 0.0, 1.0), sr);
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
}
