//! Clean boost / preamp stage.
//!
//! Transparent gain with a treble-bleed tilt: `gain_db` sets the level and
//! `tone` blends a bright high-pass path in, so high boosts keep the top end
//! (the classic "always-on" preamp trick). The stage never saturates — the
//! host's headroom (and the final safety limiter) handle peaks.

use pedal_shared::{db_to_gain, lerp, one_pole_hp};

/// Per-channel state.
#[derive(Clone, Default)]
pub struct State {
    pub hp_in: f32,
    pub hp_out: f32,
}

/// Immutable per-sample parameters.
pub struct Params {
    /// Boost gain in dB (0..24).
    pub gain_db: f32,
    /// Treble bleed 0..1.
    pub tone: f32,
}

/// Process one sample.
pub fn process(input: f32, state: &mut State, params: &Params, sample_rate: f32) -> f32 {
    let sr = sample_rate.max(1.0);

    // Treble bleed: blend a high-passed copy (2.5 kHz) toward the signal.
    let highs = one_pole_hp(input, &mut state.hp_in, &mut state.hp_out, 2500.0, sr);
    let bled = lerp(input, input + highs * 0.35, params.tone.clamp(0.0, 1.0));

    bled * db_to_gain(params.gain_db)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gain_applies_exactly() {
        let mut state = State::default();
        let input = 0.2;
        let out = process(input, &mut state, &Params { gain_db: 6.0, tone: 0.0 }, 44_100.0);
        let expected = input * db_to_gain(6.0);
        assert!((out - expected).abs() < 1e-5, "6 dB boost, got {out} vs {expected}");
    }

    #[test]
    fn unity_gain_is_transparent() {
        let mut state = State::default();
        let input = 0.3;
        let out = process(input, &mut state, &Params { gain_db: 0.0, tone: 0.0 }, 44_100.0);
        assert!((out - input).abs() < 1e-4, "0 dB should pass through, got {out}");
    }

    #[test]
    fn silence_stays_silent() {
        let mut state = State::default();
        for _ in 0..4410 {
            let out = process(0.0, &mut state, &Params { gain_db: 24.0, tone: 0.5 }, 44_100.0);
            assert!(out.abs() < 1e-6, "silence in, silence out");
        }
    }
}
