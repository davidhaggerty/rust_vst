use pedal_shared::{rate_samples, DiffusionNetwork, TUNING_RATE};

const MAX_DELAY_SAMPLES: usize = 96_000; // two seconds at the tuning rate

#[derive(Clone)]
pub struct State {
    buffer: Vec<f32>,
    write_idx: usize,
    diffusion: DiffusionNetwork,
}

impl State {
    pub fn new(sample_rate: f32) -> Self {
        let sr = sample_rate.max(1.0);
        Self {
            // One extra slot lets the read tap reach exactly two seconds.
            buffer: vec![0.0; rate_samples(MAX_DELAY_SAMPLES, sr) + 1],
            write_idx: 0,
            diffusion: DiffusionNetwork::new_at(sr, &[151, 211, 317, 479, 601]),
        }
    }

    fn read(&self, delay_samples: f32) -> f32 {
        let cap = self.buffer.len();
        let whole = delay_samples as usize;
        let fraction = delay_samples - whole as f32;
        let newer = (self.write_idx + cap - whole) % cap;
        let older = (newer + cap - 1) % cap;
        // A poisoned slot reads as silence so a stray NaN/inf can't recirculate
        // through the feedback and mute the loop forever.
        let v_newer = self.buffer[newer];
        let v_older = self.buffer[older];
        let v_newer = if v_newer.is_finite() { v_newer } else { 0.0 };
        let v_older = if v_older.is_finite() { v_older } else { 0.0 };
        v_newer * (1.0 - fraction) + v_older * fraction
    }

    pub fn clear(&mut self) {
        self.buffer.fill(0.0);
        self.write_idx = 0;
        self.diffusion.reset();
    }
}

impl Default for State {
    fn default() -> Self {
        Self::new(TUNING_RATE)
    }
}

pub struct Params {
    pub delay_ms: f32,
    pub feedback: f32,
    pub mix: f32,
    /// Diffusion amount 0..1 (0 = no diffusion, 1 = full smear).
    pub diffusion: f32,
}

pub fn process(input: f32, state: &mut State, params: &Params, sample_rate: f32) -> f32 {
    // Delay is the distance behind the write head, not the read head's speed.
    let cap = state.buffer.len();
    let delay_samples =
        (params.delay_ms * sample_rate.max(1.0) / 1000.0).max(1.0).min((cap - 1) as f32);
    let delayed = state.read(delay_samples);

    state.diffusion.diffusion = params.diffusion;
    let diffused = state.diffusion.process(delayed);
    state.buffer[state.write_idx] = input + diffused * params.feedback.clamp(0.0, 0.99);
    state.write_idx = (state.write_idx + 1) % cap;

    let mix = params.mix.clamp(0.0, 1.0);
    input * (1.0 - mix) + delayed * mix
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn impulse_repeats_at_the_requested_time_across_wrap_and_rates() {
        for (sr, delay) in [(44_100.0, 4_410), (48_000.0, 4_800), (96_000.0, 9_600)] {
            let mut state = State::new(sr);
            let params = Params { delay_ms: 100.0, feedback: 0.5, mix: 1.0, diffusion: 0.0 };
            // Start beside the ring boundary so the first two echoes cross it.
            state.write_idx = state.buffer.len() - 2;
            for i in 0..=3 * delay {
                let wet = process(if i == 0 { 1.0 } else { 0.0 }, &mut state, &params, sr);
                let expected =
                    if i > 0 && i % delay == 0 { 0.5_f32.powi(i / delay - 1) } else { 0.0 };
                assert_eq!(wet, expected, "{sr} Hz, frame {i}");
            }
        }
    }

    #[test]
    fn diffused_feedback_decays_and_still_passes_a_later_echo() {
        for sr in [44_100.0, 48_000.0, 96_000.0] {
            let mut state = State::new(sr);
            let params = Params { delay_ms: 50.0, feedback: 0.35 * 0.98, mix: 1.0, diffusion: 0.5 };
            let delay = sr as usize / 20;
            for amplitude in [0.5, 0.25] {
                for i in 0..2 * sr as usize {
                    let input = if i == 0 { amplitude } else { 0.0 };
                    let wet = process(input, &mut state, &params, sr);
                    assert!(wet.abs() <= 0.5, "{sr} Hz, frame {i}: runaway feedback {wet}");
                    if i == delay {
                        assert!(
                            (wet - amplitude).abs() < 1e-5,
                            "{sr} Hz: expected {amplitude}, got {wet}"
                        );
                    } else if i >= sr as usize {
                        assert!(wet.abs() < 1e-5, "{sr} Hz, frame {i}: tail still at {wet}");
                    }
                }
            }
        }
    }

    #[test]
    fn fractional_delay_splits_an_impulse_between_adjacent_samples() {
        let sr = 48_000.0;
        let mut state = State::new(sr);
        let params = Params { delay_ms: 0.09375, feedback: 0.0, mix: 1.0, diffusion: 0.0 };
        for i in 0..=6 {
            let wet = process(if i == 0 { 1.0 } else { 0.0 }, &mut state, &params, sr);
            assert_eq!(wet, if i == 4 || i == 5 { 0.5 } else { 0.0 });
        }
    }
}
