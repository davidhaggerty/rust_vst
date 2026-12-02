//! Noise gate / expander stage.
//!
//! A peak envelope follower decides whether the signal is above the
//! threshold. When it is, the gate is fully open (gain 1); when it falls
//! below the threshold minus a hysteresis gap, the gate closes down to the
//! `range` (fully silent, or a partial "expand" cut). The gain slews with a
//! fast attack on open and a user-set release on close, so notes cut in
//! instantly but the tail fades smoothly instead of clicking.

use pedal_shared::{db_to_gain, lerp, EnvelopeFollower};

pub const DEFAULT_RANGE: f32 = 1.0; // 0..1 -> 0..30 dB of cut

/// Hysteresis gap below the threshold (dB) at which the gate closes.
pub const HYSTERESIS_DB: f32 = 6.0;

/// Per-channel gate state.
#[derive(Clone)]
pub struct State {
    pub env: EnvelopeFollower,
    /// Current smoothed gate gain 0..1.
    pub gain: f32,
    /// `true` while the gate is open (for the LED readout).
    pub open: bool,
    /// Sample rate the follower was last configured for.
    last_sample_rate: f32,
    /// Last release value so `set_times` only runs when the knob moves.
    last_release_ms: f32,
}

impl Default for State {
    fn default() -> Self {
        Self {
            env: EnvelopeFollower::new(2.0, 30.0, pedal_shared::EnvFollowerMode::Peak, 44_100.0),
            gain: 1.0,
            open: true,
            last_sample_rate: 0.0,
            last_release_ms: 0.0,
        }
    }
}

/// Immutable per-sample parameters.
pub struct Params {
    /// Threshold 0..1 -> -60..-20 dB.
    pub threshold: f32,
    /// Release 0..1 -> 5..500 ms.
    pub release: f32,
    /// Range 0..1 -> 0..30 dB of cut when closed.
    pub range: f32,
}

/// Map threshold (0..1) to dB.
pub fn threshold_to_db(threshold: f32) -> f32 {
    lerp(-60.0, -20.0, threshold.clamp(0.0, 1.0))
}

/// Map release (0..1) to ms.
pub fn release_to_ms(release: f32) -> f32 {
    lerp(5.0, 500.0, release.clamp(0.0, 1.0))
}

/// Map range (0..1) to dB of cut.
pub fn range_to_db(range: f32) -> f32 {
    lerp(0.0, 30.0, range.clamp(0.0, 1.0))
}

/// Process one sample.
pub fn process(input: f32, state: &mut State, params: &Params, sample_rate: f32) -> f32 {
    let sr = sample_rate.max(1.0);

    if (sr - state.last_sample_rate).abs() > 0.5 {
        state.env.set_sample_rate(sr);
        state.last_sample_rate = sr;
    }
    let release_ms = release_to_ms(params.release);
    if (release_ms - state.last_release_ms).abs() > 0.5 {
        state.env.set_times(2.0, release_ms);
        state.last_release_ms = release_ms;
    }

    let env = state.env.process(input);
    let env_db = 20.0 * env.max(1e-6).log10();
    let threshold_db = threshold_to_db(params.threshold);

    // Hysteresis: open above the threshold, close 6 dB below it.
    if env_db > threshold_db {
        state.open = true;
    } else if env_db < threshold_db - HYSTERESIS_DB {
        state.open = false;
    }

    let target = if state.open { 1.0 } else { db_to_gain(-range_to_db(params.range)) };

    // Fast attack on open; user release on close.
    let tau = if target > state.gain {
        0.002 // 2 ms
    } else {
        (release_ms / 1000.0).max(0.002)
    };
    let alpha = (-1.0 / (sr * tau)).exp();
    state.gain += (target - state.gain) * (1.0 - alpha);

    input * state.gain
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(th: f32, rel: f32, range: f32) -> Params {
        Params { threshold: th, release: rel, range }
    }

    #[test]
    fn below_threshold_is_gated() {
        // Very quiet constant tone (-70 dB) with threshold at -40 dB: the
        // gate must close toward (near) silence.
        let sr = 44_100.0;
        let mut state = State::default();
        let n = (2.0 * sr) as usize;
        let mut out = vec![0.0_f32; n];
        for (i, sample) in out.iter_mut().enumerate() {
            let input = 0.0003 * (std::f32::consts::TAU * 440.0 * i as f32 / sr).sin();
            *sample = process(input, &mut state, &params(0.55, 0.5, 1.0), sr);
        }
        // The gate starts open and closes with the release time constant, so
        // measure the settled tail (last 25%) rather than the transient.
        let peak = out[n - n / 4..].iter().fold(0.0_f32, |a, &s| a.max(s.abs()));
        assert!(peak < 0.0003 * 0.1, "gate should cut a -70 dB tone hard, settled peak {peak}");
    }

    #[test]
    fn above_threshold_passes_through() {
        let sr = 44_100.0;
        let mut state = State::default();
        let n = (0.3 * sr) as usize;
        let mut peak = 0.0_f32;
        for i in 0..n {
            let input = 0.5 * (std::f32::consts::TAU * 440.0 * i as f32 / sr).sin();
            let out = process(input, &mut state, &params(0.55, 0.5, 1.0), sr);
            peak = peak.max(out.abs());
        }
        assert!(peak > 0.45, "gate should pass a loud tone essentially unchanged, peak {peak}");
    }

    #[test]
    fn range_limits_the_cut() {
        // A partial range (-6 dB) means the gate never fully silences.
        let sr = 44_100.0;
        let mut state = State::default();
        let n = (2.0 * sr) as usize;
        let mut out = vec![0.0_f32; n];
        for (i, sample) in out.iter_mut().enumerate() {
            let input = 0.0003 * (std::f32::consts::TAU * 440.0 * i as f32 / sr).sin();
            *sample = process(input, &mut state, &params(0.55, 0.3, 0.2), sr);
        }
        // range 0.2 -> ~6 dB cut -> closed gain ~0.5 (settled tail).
        let peak = out[n - n / 4..].iter().fold(0.0_f32, |a, &s| a.max(s.abs()));
        assert!(
            peak > 0.0003 * 0.5 * 0.5,
            "limited range should stop well above full mute, settled peak {peak}"
        );
    }
}
