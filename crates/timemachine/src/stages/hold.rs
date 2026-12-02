//! Freeze delay stage.
//!
//! A feedback delay whose `hold` switch forces the feedback to unity while
//! engaged: the echo stops decaying and loops forever (a "freeze" for pad
//! work). Releasing hold restores the normal feedback decay.

use pedal_shared::{one_pole_lp, rate_samples_pow2, read_ring};

pub const BUFFER_SIZE: usize = 131_072; // power of two

/// Per-channel state.
#[derive(Clone)]
pub struct State {
    pub buffer: Vec<f32>,
    pub write_idx: usize,
    pub tone_state: f32,
    pub fb_tap: f32,
}

impl State {
    /// State for `sample_rate`. The line is allocated in *time*, so a 96 kHz
    /// host gets twice the buffer instead of a delay whose knob stops working
    /// halfway up.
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
    /// Feedback 0..0.9 (overridden to 1.0 while held).
    pub feedback: f32,
    /// Freeze/hold engaged?
    pub hold: bool,
    /// Tone 0..1 on the feedback path.
    pub tone: f32,
}

/// Process one sample.
pub fn process(input: f32, state: &mut State, params: &Params, sample_rate: f32) -> f32 {
    let sr = sample_rate.max(1.0);
    let delay =
        (params.time_ms * sr / 1000.0).clamp(1.0, (state.buffer.len() as f32 * 0.5).max(1.0));

    // Feedback: unity while held, user value otherwise.
    let fb = if params.hold { 1.0 } else { params.feedback.clamp(0.0, 0.9) };

    let read_pos = state.write_idx as f32 - delay;
    let wet = read_ring(&state.buffer, read_pos);

    // Tone the feedback (a held loop still darkens slightly).
    let cutoff = 500.0 + params.tone * 8_000.0;
    state.tone_state = one_pole_lp(state.fb_tap, state.tone_state, cutoff, sr);

    state.buffer[state.write_idx] = input + state.tone_state * fb;
    state.write_idx = (state.write_idx + 1) & (state.buffer.len() - 1);
    state.fb_tap = wet;

    wet
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(time: f32, fb: f32, hold: bool, tone: f32) -> Params {
        Params { time_ms: time, feedback: fb, hold, tone }
    }

    fn run_echo(fb: f32, hold: bool) -> f32 {
        // Impulse; measure the echo level at the 3rd repeat (~3*delay).
        let sr = 44_100.0;
        let mut state = State::default();
        let time = (100.0 * sr / 1000.0) as usize;
        let n = time * 3 + 200;
        let mut third = 0.0_f32;
        for i in 0..n {
            let input = if i == 0 { 1.0 } else { 0.0 };
            let out = process(input, &mut state, &params(100.0, fb, hold, 1.0), sr);
            if i > time * 3 - 100 && i < time * 3 + 100 {
                third = third.max(out.abs());
            }
        }
        third
    }

    #[test]
    fn hold_keeps_the_echo_looping() {
        // With hold, the third echo is nearly as loud as the first; without
        // it (fb 0.5), the third echo is much quieter.
        let held = run_echo(0.5, true);
        let decayed = run_echo(0.5, false);
        assert!(held > 0.3, "held echo should loop strongly, got {held}");
        assert!(held > decayed * 3.0, "hold should beat natural decay: held {held} vs {decayed}");
    }

    #[test]
    fn silence_stays_silent() {
        let mut state = State::default();
        for _ in 0..4410 {
            let out = process(0.0, &mut state, &params(400.0, 0.5, true, 0.5), 44_100.0);
            assert!(out.abs() < 1e-6, "silence in, silence out");
        }
    }
}
