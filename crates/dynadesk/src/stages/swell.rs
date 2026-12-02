//! Auto-volume swell stage (Slow Gear style).
//!
//! Instead of constant tremolo, the whole signal ducks to (nearly) silence
//! and only *swells* back in when the input rises past a trigger threshold —
//! the "reverse-ish" picking swell of dream-pop/shoegaze.
//!
//! ```text
//! env = peak follower(input)
//! if env crosses threshold  -> gain target = 1, rises at `attack` rate
//! if env drops past release -> gain target = depth, falls at `release` rate
//! ```
//!
//! The gain is a one-pole-ish approach to its target with separate up/down
//! time constants, so swells feel like a slow volume pedal and the fall-back
//! feels like a quick mute. The current gain is exposed (`gain`) so the UI
//! can drive a LED ladder in real time.

use pedal_shared::{lerp, EnvelopeFollower};

pub const DEFAULT_DEPTH: f32 = 1.0;

/// Per-channel swell state.
#[derive(Clone)]
pub struct State {
    pub env: EnvelopeFollower,
    /// Current output gain 0..1.
    pub gain: f32,
    /// `true` while the swell is rising (used to pick the time constant).
    pub rising: bool,
    /// Sample rate the follower was last configured for.
    last_sample_rate: f32,
}

impl Default for State {
    fn default() -> Self {
        Self {
            env: EnvelopeFollower::new(4.0, 250.0, pedal_shared::EnvFollowerMode::Peak, 44_100.0),
            gain: 0.0,
            rising: false,
            last_sample_rate: 0.0,
        }
    }
}

/// Immutable per-sample parameters.
pub struct Params {
    /// Trigger sensitivity 0..1 (0 = triggers on tiny picks).
    pub threshold: f32,
    /// Swell attack 0..1 -> up to 5 s.
    pub attack: f32,
    /// Swell release 0..1 -> up to 2 s.
    pub release: f32,
    /// Swell depth 0..1 (1 = swell from silence).
    pub depth: f32,
}

/// Map attack (0..1) to seconds.
pub fn attack_to_sec(attack: f32) -> f32 {
    lerp(0.05, 5.0, attack.clamp(0.0, 1.0))
}

/// Map release (0..1) to seconds.
pub fn release_to_sec(release: f32) -> f32 {
    lerp(0.05, 2.0, release.clamp(0.0, 1.0))
}

/// Map threshold (0..1) to an envelope level in [0, 1).
pub fn threshold_to_level(threshold: f32) -> f32 {
    // 0 -> ~0.01 (very sensitive), 1 -> ~0.6 (needs a hard pick).
    lerp(0.01, 0.6, threshold.clamp(0.0, 1.0))
}

/// Process one sample, returning the gain-swelled output.
pub fn process(input: f32, state: &mut State, params: &Params, sample_rate: f32) -> f32 {
    let sr = sample_rate.max(1.0);

    // Keep the follower aligned with the host rate.
    if (sr - state.last_sample_rate).abs() > 0.5 {
        state.env.set_sample_rate(sr);
        state.last_sample_rate = sr;
    }

    let env = state.env.process(input);

    // Trigger logic with hysteresis: rise past the threshold to arm, fall
    // below it (release_level) to disarm — the swell returns to silence and
    // the next pick swells again.
    let trigger = threshold_to_level(params.threshold);
    let release_level = trigger * 0.5;

    if env > trigger {
        state.rising = true;
    } else if env < release_level {
        state.rising = false;
    }

    // Depth caps the swell's peak volume; the resting level is silence.
    let target = if state.rising { params.depth.clamp(0.0, 1.0) } else { 0.0 };

    // Separate up/down time constants.
    let tau = if state.rising {
        attack_to_sec(params.attack)
    } else {
        release_to_sec(params.release).max(0.02)
    };
    let alpha = (-1.0 / (sr * tau)).exp();
    state.gain += (target - state.gain) * (1.0 - alpha);

    input * state.gain
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(th: f32, atk: f32, rel: f32, depth: f32) -> Params {
        Params { threshold: th, attack: atk, release: rel, depth }
    }

    #[test]
    fn silent_input_stays_silent() {
        let mut state = State::default();
        for _ in 0..4410 {
            let out = process(0.0, &mut state, &params(0.3, 0.4, 0.3, 1.0), 44_100.0);
            assert!(out.abs() < 1e-6, "silence in, silence out, got {out}");
        }
    }

    #[test]
    fn loud_input_swells_in_then_mutes() {
        // 1 kHz sine at 0.5 with threshold 0.3 (trigger ~0.25): the gain must
        // ramp 0 -> ~1 within ~3x the attack time, then decay back to ~0 once
        // the input stops.
        let sr = 44_100.0;
        let mut state = State::default();
        let atk_s = attack_to_sec(0.5); // ~2.5 s
        let total = (atk_s * 3.0 * sr) as usize + 4410;

        // Phase 1: constant input.
        let mut peak_gain = 0.0_f32;
        let mut out;
        for i in 0..total {
            let input = 0.5 * (std::f32::consts::TAU * 1000.0 * i as f32 / sr).sin();
            out = process(input, &mut state, &params(0.3, 0.5, 0.4, 1.0), sr);
            peak_gain = peak_gain.max(out.abs());
        }
        assert!(
            (0.5 - peak_gain).abs() < 0.05,
            "swell should reach full amplitude, peak {peak_gain}"
        );

        // Phase 2: silence must let the gain fall back. Release is ~0.83 s,
        // so give it ~5 time constants (4 s) to settle well below silence.
        for _ in 0..(4 * sr as usize) {
            process(0.0, &mut state, &params(0.3, 0.5, 0.4, 1.0), sr);
        }
        assert!(state.gain < 0.05, "gain should decay after silence: {}", state.gain);
    }

    #[test]
    fn depth_limits_swell() {
        // depth = 0.4 => the resting gain stays at 0.4, so a constant input
        // that has triggered a swell still only passes through at 0.4 scale.
        let sr = 44_100.0;
        let mut state = State::default();
        let n = (2.5 * sr) as usize;
        let mut peak = 0.0_f32;
        for i in 0..n {
            let input = 0.5 * (std::f32::consts::TAU * 440.0 * i as f32 / sr).sin();
            let out = process(input, &mut state, &params(0.3, 0.2, 0.3, 0.4), sr);
            peak = peak.max(out.abs());
        }
        assert!(
            (peak - 0.2).abs() < 0.04,
            "depth 0.4 should cap output at 0.4 * 0.5 = 0.2, got {peak}"
        );
    }
}
