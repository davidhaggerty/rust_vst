//! Envelope-following auto-wah stage.
//!
//! A peak envelope follower tracks the input level and sweeps a zero-delay
//! state-variable filter (band-pass or low-pass) — the classic "wah-wah" when
//! the cutoff rises with picking dynamics. The sweep direction can be
//! inverted (`Down`) or V-shaped (`Both`) for the ducking "mute wah" trick.
//!
//! Uses the shared `EnvelopeFollower` and `svf_process` (ZDF, unconditionally
//! stable) from `pedal_shared`. Attack/release coefficients are only
//! recomputed when the knob values actually move.

use nice_plug::prelude::Enum;
use pedal_shared::{
    fast_tanh, lerp, svf_process, tone_to_cutoff, EnvelopeFollower, SvfMode, SvfState,
};

pub const DEFAULT_SENS: f32 = 0.6;
pub const DEFAULT_FREQ: f32 = 0.35;
pub const DEFAULT_Q: f32 = 0.55;
pub const DEFAULT_ATTACK: f32 = 0.25;
pub const DEFAULT_RELEASE: f32 = 0.35;
pub const DEFAULT_DRIVE: f32 = 0.1;
pub const DEFAULT_MIX: f32 = 0.8;

/// Which way the cutoff moves with the envelope.
#[derive(Enum, Clone, Copy, PartialEq, Eq, Debug)]
pub enum SweepDir {
    #[id = "up"]
    Up,
    #[id = "down"]
    Down,
    #[id = "both"]
    Both,
}

/// Filter topology for the wah.
#[derive(Enum, Clone, Copy, PartialEq, Eq, Debug)]
pub enum FilterMode {
    #[id = "band"]
    Band,
    #[id = "low"]
    Low,
}

impl FilterMode {
    fn to_svf(self) -> SvfMode {
        match self {
            FilterMode::Band => SvfMode::BandPass,
            FilterMode::Low => SvfMode::LowPass,
        }
    }
}

/// Per-channel auto-wah state.
#[derive(Clone)]
pub struct State {
    pub env: EnvelopeFollower,
    pub svf: SvfState,
    /// Last attack/release values so `set_times` (two exp calls) only runs
    /// when the knobs move.
    pub last_attack_ms: f32,
    pub last_release_ms: f32,
    /// Sample rate the envelope coefficients were built for. The follower's
    /// coefficients are per-sample constants, so they have to be rebuilt when
    /// the host runs at a different rate — otherwise the attack/release times
    /// on the knob drift with the project sample rate.
    pub last_sample_rate: f32,
}

impl Default for State {
    fn default() -> Self {
        Self {
            env: EnvelopeFollower::default(),
            svf: SvfState::default(),
            last_attack_ms: 0.0,
            last_release_ms: 0.0,
            last_sample_rate: 0.0,
        }
    }
}

/// Immutable per-sample parameters.
pub struct Params {
    /// Envelope sensitivity 0..1 (octaves of travel at full envelope).
    pub sens: f32,
    /// Base cutoff position 0..1 (maps to ~300 Hz..3 kHz).
    pub freq: f32,
    /// Filter resonance 0..1.
    pub q: f32,
    /// Sweep direction.
    pub sweep_dir: SweepDir,
    /// Envelope attack in ms.
    pub attack_ms: f32,
    /// Envelope release in ms.
    pub release_ms: f32,
    /// Filter topology.
    pub mode: FilterMode,
    /// Pre-drive saturation 0..1.
    pub drive: f32,
    /// Dry/filtered blend 0..1.
    pub mix: f32,
}

/// Map attack (0..1) to ms.
pub fn attack_to_ms(attack: f32) -> f32 {
    lerp(1.0, 120.0, attack.clamp(0.0, 1.0))
}

/// Map release (0..1) to ms.
pub fn release_to_ms(release: f32) -> f32 {
    lerp(10.0, 600.0, release.clamp(0.0, 1.0))
}

/// Normalized envelope drive 0..1 (what the UI scope should draw).
pub fn envelope_to_drive(env: f32, sens: f32, dir: SweepDir) -> f32 {
    let e = env.clamp(0.0, 1.0);
    let d = match dir {
        SweepDir::Up => e,
        SweepDir::Down => 1.0 - e,
        SweepDir::Both => (e - 0.5).abs() * 2.0,
    };
    (d * sens.clamp(0.0, 1.0)).clamp(0.0, 1.0)
}

/// Process one sample. `_side` is unused here (mono filter per channel).
pub fn process(
    input: f32,
    state: &mut State,
    _side: f32,
    params: &Params,
    sample_rate: f32,
) -> f32 {
    let sr = sample_rate.max(1.0);

    // Rebuild the follower's coefficients when the host rate changes, before
    // any timing update looks at them.
    if (sr - state.last_sample_rate).abs() > 0.5 {
        state.env.set_sample_rate(sr);
        state.last_sample_rate = sr;
    }

    // Update envelope times only when the knobs actually move.
    if (params.attack_ms - state.last_attack_ms).abs() > 0.5
        || (params.release_ms - state.last_release_ms).abs() > 0.5
    {
        state.env.set_times(params.attack_ms, params.release_ms);
        state.last_attack_ms = params.attack_ms;
        state.last_release_ms = params.release_ms;
    }

    let env = state.env.process(input);

    // Pre-drive saturation (clean at 0).
    let driven = if params.drive > 0.001 {
        let gain = 1.0 + params.drive * 3.0;
        lerp(input, fast_tanh(input * gain), params.drive)
    } else {
        input
    };

    // Sweep the cutoff: base position ± up to ~2.5 octaves at full sens.
    let drive = envelope_to_drive(env, params.sens, params.sweep_dir);
    let base = tone_to_cutoff(params.freq, 300.0, 3000.0);
    let cutoff = (base * 2.0_f32.powf(drive * 2.5)).max(80.0).min(sr * 0.45);

    let wet = svf_process(driven, &mut state.svf, cutoff, params.q, params.mode.to_svf(), sr);

    driven * (1.0 - params.mix.clamp(0.0, 1.0)) + wet * params.mix.clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params() -> Params {
        Params {
            sens: 1.0,
            freq: 0.35,
            q: 0.5,
            sweep_dir: SweepDir::Up,
            attack_ms: 40.0,
            release_ms: 200.0,
            mode: FilterMode::Low,
            drive: 0.0,
            mix: 0.5,
        }
    }

    /// Milliseconds from a step input to 90% of the envelope. The follower's
    /// coefficients are per-sample, so this number is only stable across
    /// sample rates if the stage hands the follower the host rate.
    fn rise_time_ms(sample_rate: f32) -> f32 {
        let mut state = State::default();
        let params = params();
        // Let the timing update settle at this rate first.
        for _ in 0..64 {
            process(0.0, &mut state, 0.0, &params, sample_rate);
        }
        let limit = (2.0 * sample_rate) as usize;
        for i in 0..limit {
            process(1.0, &mut state, 0.0, &params, sample_rate);
            if state.env.envelope >= 0.9 {
                return i as f32 / sample_rate * 1000.0;
            }
        }
        f32::INFINITY
    }

    #[test]
    fn envelope_time_follows_the_knob_at_any_sample_rate() {
        let at_44k = rise_time_ms(44_100.0);
        let at_96k = rise_time_ms(96_000.0);
        assert!(at_44k.is_finite() && at_96k.is_finite());
        // A 40 ms attack lands near 90 ms to 90%; the exact figure does not
        // matter, but it must be the same in milliseconds at both rates.
        let drift = (at_44k - at_96k).abs() / at_44k.max(at_96k);
        assert!(
            drift < 0.1,
            "envelope attack drifts with sample rate: {at_44k} ms at 44.1 kHz vs \
             {at_96k} ms at 96 kHz"
        );
    }

    #[test]
    fn envelope_time_is_rebuilt_when_the_host_rate_changes() {
        // One instance can be re-activated at a new rate; the second rate must
        // not inherit the first rate's coefficients.
        let mut state = State::default();
        let params = params();
        for _ in 0..4_800 {
            process(0.0, &mut state, 0.0, &params, 44_100.0);
        }
        let before = state.last_sample_rate;
        for _ in 0..64 {
            process(0.0, &mut state, 0.0, &params, 96_000.0);
        }
        assert_eq!(before, 44_100.0);
        assert_eq!(state.last_sample_rate, 96_000.0);
    }
}
