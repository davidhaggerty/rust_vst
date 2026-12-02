//! Gated fuzz stage.
//!
//! A hard two-stage tanh fuzz with a small bias for the asymmetric sputter,
//! followed by an envelope-driven *gate*: when the input dips below the gate
//! threshold the output mutes (with a fast slew), producing the stuttering
//! "velcro" decay. Tone darkens the top, level sets the output.

use pedal_shared::{fast_tanh, lerp, one_pole_lp, EnvFollowerMode, EnvelopeFollower};

pub const DEFAULT_LEVEL_DB: f32 = 0.0;
pub const DEFAULT_MASTER_DB: f32 = 0.0;

/// Per-channel state.
#[derive(Clone)]
pub struct State {
    pub env: EnvelopeFollower,
    pub tone_state: f32,
    last_sr: f32,
}

impl Default for State {
    fn default() -> Self {
        Self {
            env: EnvelopeFollower::new(1.0, 80.0, EnvFollowerMode::Peak, 44_100.0),
            tone_state: 0.0,
            last_sr: 0.0,
        }
    }
}

/// Immutable per-sample parameters.
pub struct Params {
    /// Fuzz amount 0..1.
    pub fuzz: f32,
    /// Gate amount 0..1 (0 = always on, 1 = tight velcro).
    pub gate: f32,
    /// Tone 0..1.
    pub tone: f32,
    /// Output level dB.
    pub level_db: f32,
}

/// Gate threshold (input amplitude) for the given gate amount.
pub fn gate_threshold(gate: f32) -> f32 {
    lerp(0.0001, 0.05, gate.clamp(0.0, 1.0))
}

/// Process one sample.
pub fn process(input: f32, state: &mut State, params: &Params, sample_rate: f32) -> f32 {
    let sr = sample_rate.max(1.0);

    if (sr - state.last_sr).abs() > 0.5 {
        state.env.set_sample_rate(sr);
        state.last_sr = sr;
    }

    let fuzz = params.fuzz.clamp(0.0, 1.0);

    // Two-stage hard fuzz with a small bias (the asymmetric sputter).
    let gain = 1.0 + fuzz * 60.0;
    let stage1 = fast_tanh(input * gain + 0.02);
    let stage2 = fast_tanh(stage1 * gain * 0.6);
    let fuzzed = lerp(input, stage2, fuzz);

    // Envelope-driven gate (the velcro muting): open above the threshold,
    // fully muted below it. The envelope's release smooths the transition,
    // so the decay sputters without clicking.
    let env = state.env.process(input.abs());
    let thresh = gate_threshold(params.gate);
    let gated = if env > thresh { fuzzed } else { 0.0 };

    // Tone LP.
    let cutoff = 500.0 + params.tone * 8_000.0;
    state.tone_state = one_pole_lp(gated, state.tone_state, cutoff, sr);

    state.tone_state * pedal_shared::db_to_gain(params.level_db)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(fuzz: f32, gate: f32, tone: f32, level: f32) -> Params {
        Params { fuzz, gate, tone, level_db: level }
    }

    #[test]
    fn fuzz_bounds_hot_input() {
        let sr = 44_100.0;
        let mut state = State::default();
        let mut peak = 0.0_f32;
        for i in 0..sr as usize {
            let input = 3.0 * (std::f32::consts::TAU * 220.0 * i as f32 / sr).sin();
            let out = process(input, &mut state, &params(1.0, 0.0, 1.0, 0.0), sr);
            peak = peak.max(out.abs());
        }
        assert!(peak < 1.2, "fuzz must bound the output, peak {peak}");
        assert!(peak > 0.3, "and still pass signal, peak {peak}");
    }

    #[test]
    fn gate_mutes_quiet_input() {
        let sr = 44_100.0;
        let mut state = State::default();
        // Quiet input far below the gate threshold.
        let mut peak = 0.0_f32;
        for i in 0..(sr as usize) {
            let input = 0.001 * (std::f32::consts::TAU * 440.0 * i as f32 / sr).sin();
            let out = process(input, &mut state, &params(0.8, 1.0, 1.0, 0.0), sr);
            peak = peak.max(out.abs());
        }
        assert!(peak < 0.01, "gate should mute a quiet input, peak {peak}");
    }

    #[test]
    fn loud_input_opens_the_gate() {
        let sr = 44_100.0;
        let mut state = State::default();
        let mut peak = 0.0_f32;
        for i in 0..(sr as usize) {
            let input = 0.4 * (std::f32::consts::TAU * 220.0 * i as f32 / sr).sin();
            let out = process(input, &mut state, &params(0.8, 1.0, 1.0, 0.0), sr);
            peak = peak.max(out.abs());
        }
        assert!(peak > 0.1, "loud input should pass the gate, peak {peak}");
    }
}
