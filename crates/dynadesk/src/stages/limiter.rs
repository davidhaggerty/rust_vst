//! Limiter stage.
//!
//! A fast peak limiter: the gain is reduced so the output never exceeds the
//! ceiling. The attack is near-instant (a one-sample lookahead-style peak
//! tracker) and the release is user-set, so transients are caught hard but
//! the recovery is smooth. `makeup` restores perceived level.

use pedal_shared::{db_to_gain, lerp};

pub const DEFAULT_CEILING_DB: f32 = -3.0;

/// Per-channel state.
#[derive(Clone)]
pub struct State {
    /// Current gain (linear); starts transparent.
    pub gain: f32,
    /// Peak tracker.
    pub peak: f32,
}

impl Default for State {
    fn default() -> Self {
        Self { gain: 1.0, peak: 0.0 }
    }
}

/// Immutable per-sample parameters.
pub struct Params {
    /// Ceiling in dB (0..-12).
    pub ceiling_db: f32,
    /// Release 0..1 -> 10..400 ms.
    pub release: f32,
    /// Makeup in dB.
    pub makeup_db: f32,
}

/// Map release (0..1) to ms.
pub fn release_to_ms(release: f32) -> f32 {
    lerp(10.0, 400.0, release.clamp(0.0, 1.0))
}

/// Process one sample.
pub fn process(input: f32, state: &mut State, params: &Params, sample_rate: f32) -> f32 {
    let sr = sample_rate.max(1.0);

    let ceiling = db_to_gain(params.ceiling_db);

    // Peak track with instant attack and user release.
    let abs = input.abs();
    let release_alpha = (-1.0 / (sr * (release_to_ms(params.release) / 1000.0))).exp();
    if abs > state.peak {
        state.peak = abs;
    } else {
        state.peak = state.peak * release_alpha + abs * (1.0 - release_alpha);
    }

    // Required gain to pin the peak at the ceiling.
    let target = if state.peak > ceiling { ceiling / state.peak.max(1e-6) } else { 1.0 };
    // Instant attack on the gain, smoothed release.
    if target < state.gain {
        state.gain = target;
    } else {
        state.gain += (target - state.gain) * (1.0 - release_alpha);
    }

    input * state.gain * db_to_gain(params.makeup_db)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(ceiling: f32, release: f32, makeup: f32) -> Params {
        Params { ceiling_db: ceiling, release, makeup_db: makeup }
    }

    #[test]
    fn hot_input_is_pinned_to_the_ceiling() {
        let sr = 44_100.0;
        let mut state = State::default();
        let ceiling = db_to_gain(-6.0); // 0.5
        let n = (0.3 * sr) as usize;
        let mut peak = 0.0_f32;
        for i in 0..n {
            let input = 1.0 * (std::f32::consts::TAU * 220.0 * i as f32 / sr).sin();
            let out = process(input, &mut state, &params(-6.0, 0.4, 0.0), sr);
            peak = peak.max(out.abs());
        }
        assert!(peak <= ceiling + 1e-4, "output must stay under the ceiling, peak {peak}");
        assert!(peak > ceiling * 0.9, "and it should reach the ceiling");
    }

    #[test]
    fn quiet_input_passes_through() {
        let mut state = State::default();
        let input = 0.1;
        let out = process(input, &mut state, &params(-6.0, 0.4, 0.0), 44_100.0);
        assert!((out - input).abs() < 1e-5, "quiet input passes through");
    }

    #[test]
    fn silence_stays_silent() {
        let mut state = State::default();
        for _ in 0..4410 {
            let out = process(0.0, &mut state, &params(-6.0, 0.4, 0.0), 44_100.0);
            assert!(out.abs() < 1e-6, "silence in, silence out");
        }
    }
}
