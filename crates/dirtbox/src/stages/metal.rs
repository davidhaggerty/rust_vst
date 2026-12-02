//! High-gain distortion stage.
//!
//! The classic metal recipe: a hot pre-gain slams an asymmetric hard clip
//! (with a bias for even harmonics), a simple mid-scoop tone stack shapes
//! the top, and a noise gate mutes quiet passages so the high gain stays
//! silent between riffs. Post-gain sets the output level.

use pedal_shared::{fast_tanh, lerp, one_pole_hp, one_pole_lp, EnvFollowerMode, EnvelopeFollower};

pub const DEFAULT_LEVEL_DB: f32 = 0.0;

/// Per-channel state.
#[derive(Clone)]
pub struct State {
    pub env: EnvelopeFollower,
    pub hp_in: f32,
    pub hp_out: f32,
    pub lp_state: f32,
    last_sr: f32,
}

impl Default for State {
    fn default() -> Self {
        Self {
            env: EnvelopeFollower::new(2.0, 120.0, EnvFollowerMode::Peak, 44_100.0),
            hp_in: 0.0,
            hp_out: 0.0,
            lp_state: 0.0,
            last_sr: 0.0,
        }
    }
}

/// Immutable per-sample parameters.
pub struct Params {
    /// Pre-gain 0..1.
    pub gain: f32,
    /// Tone 0..1 (0 = darker, 1 = brighter).
    pub tone: f32,
    /// Noise gate amount 0..1.
    pub gate: f32,
    /// Output level dB.
    pub level_db: f32,
}

/// Gate threshold for the gate amount.
pub fn gate_threshold(gate: f32) -> f32 {
    lerp(0.0005, 0.03, gate.clamp(0.0, 1.0))
}

/// Process one sample.
pub fn process(input: f32, state: &mut State, params: &Params, sample_rate: f32) -> f32 {
    let sr = sample_rate.max(1.0);

    if (sr - state.last_sr).abs() > 0.5 {
        state.env.set_sample_rate(sr);
        state.last_sr = sr;
    }

    let gain = params.gain.clamp(0.0, 1.0);
    let g = 1.0 + gain * 120.0;

    // Asymmetric hard clip (the bias adds even harmonics / chunk).
    let pre = input * g;
    let sym = fast_tanh(pre);
    let asym = fast_tanh(pre * 1.15 + 0.05);
    let clipped = lerp(sym, asym, 0.5);

    // Mid-scoop tone: blend a high-passed "presence" copy in, and a low-pass
    // for darkness; the result is brighter at tone 1.
    let hp = one_pole_hp(clipped, &mut state.hp_in, &mut state.hp_out, 1200.0, sr);
    let lp = one_pole_lp(clipped, state.lp_state, 600.0 + params.tone * 5_000.0, sr);
    state.lp_state = lp;
    let shaped = lerp(lp, clipped + hp * 0.4, params.tone);

    // Noise gate: mute when the input envelope is below the threshold.
    let env = state.env.process(input.abs());
    let gated = if env > gate_threshold(params.gate) { shaped } else { 0.0 };

    gated * pedal_shared::db_to_gain(params.level_db)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(gain: f32, tone: f32, gate: f32, level: f32) -> Params {
        Params { gain, tone, gate, level_db: level }
    }

    #[test]
    fn high_gain_bounds_hot_input() {
        let sr = 44_100.0;
        let mut state = State::default();
        let mut peak = 0.0_f32;
        for i in 0..sr as usize {
            let input = 2.0 * (std::f32::consts::TAU * 200.0 * i as f32 / sr).sin();
            let out = process(input, &mut state, &params(1.0, 0.5, 0.0, 0.0), sr);
            peak = peak.max(out.abs());
        }
        assert!(peak < 1.2, "the clipper must bound the output, peak {peak}");
        assert!(peak > 0.3, "and still pass signal, peak {peak}");
    }

    #[test]
    fn gate_mutes_quiet_input() {
        let sr = 44_100.0;
        let mut state = State::default();
        let mut peak = 0.0_f32;
        for i in 0..sr as usize {
            let input = 0.0005 * (std::f32::consts::TAU * 440.0 * i as f32 / sr).sin();
            let out = process(input, &mut state, &params(1.0, 0.5, 1.0, 0.0), sr);
            peak = peak.max(out.abs());
        }
        assert!(peak < 0.01, "the gate should mute quiet input, peak {peak}");
    }

    #[test]
    fn tone_changes_the_spectrum() {
        // A 3 kHz tone passes brighter at tone 1 than tone 0.
        let sr = 44_100.0;
        let run = |tone: f32| {
            let mut state = State::default();
            let n = (0.2 * sr) as usize;
            let mut peak = 0.0_f32;
            for i in 0..n {
                let input = 0.5 * (std::f32::consts::TAU * 3000.0 * i as f32 / sr).sin();
                let out = process(input, &mut state, &params(0.8, tone, 0.0, 0.0), sr);
                peak = peak.max(out.abs());
            }
            peak
        };
        let bright = run(1.0);
        let dark = run(0.0);
        assert!(bright > dark * 1.2, "bright {bright} should exceed dark {dark}");
    }
}
