//! Three-band parallel EQ stage.
//!
//! Three zero-delay state-variable peaks (shared `svf_process`) sit in
//! parallel: a fixed ~250 Hz low band, a user-swept mid band, and a fixed
//! ~4 kHz high band. Each band's gain (in dB) scales its contribution and the
//! three outputs are summed back onto the dry signal:
//!
//! ```text
//! out = dry + low_band * g_low + mid_band * g_mid + high_band * g_high
//! ```
//!
//! With all gains at 0 dB the pedal is a perfect pass-through; the SVF is
//! unconditionally stable, so even extreme boosts stay clean.

use pedal_shared::{db_to_gain, svf_process, SvfMode, SvfState};

pub const LOW_BAND_HZ: f32 = 250.0;
pub const HIGH_BAND_HZ: f32 = 4000.0;

/// Per-channel EQ state.
#[derive(Clone, Default)]
pub struct State {
    pub low: SvfState,
    pub mid: SvfState,
    pub high: SvfState,
}

/// Immutable per-sample parameters.
pub struct Params {
    /// Low-band gain in dB (-12..12).
    pub low_db: f32,
    /// Mid-band center frequency in Hz.
    pub mid_freq_hz: f32,
    /// Mid-band resonance 0..1.
    pub mid_q: f32,
    /// Mid-band gain in dB (-12..12).
    pub mid_db: f32,
    /// High-band gain in dB (-12..12).
    pub high_db: f32,
}

/// Process one sample.
pub fn process(input: f32, state: &mut State, params: &Params, sample_rate: f32) -> f32 {
    let sr = sample_rate.max(1.0);

    let low = svf_process(input, &mut state.low, LOW_BAND_HZ, 0.55, SvfMode::BandPass, sr);
    let mid = svf_process(
        input,
        &mut state.mid,
        params.mid_freq_hz.max(40.0).min(sr * 0.45),
        params.mid_q.clamp(0.0, 1.0),
        SvfMode::BandPass,
        sr,
    );
    let high = svf_process(input, &mut state.high, HIGH_BAND_HZ, 0.55, SvfMode::BandPass, sr);

    // A band's coefficient is db_to_gain(g) - 1 so 0 dB adds nothing and the
    // pedal is a perfect pass-through with all knobs centered.
    input
        + low * (db_to_gain(params.low_db) - 1.0)
        + mid * (db_to_gain(params.mid_db) - 1.0)
        + high * (db_to_gain(params.high_db) - 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_gains_are_passthrough() {
        let mut state = State::default();
        let params =
            Params { low_db: 0.0, mid_freq_hz: 800.0, mid_q: 0.6, mid_db: 0.0, high_db: 0.0 };
        let input = 0.31;
        let out = process(input, &mut state, &params, 44_100.0);
        assert!((out - input).abs() < 1e-5, "0 dB gains must pass through");
    }

    #[test]
    fn boosting_mid_changes_spectrum() {
        // A 800 Hz sine through a +12 dB mid band must be louder than through
        // a -12 dB mid band (the band sits on the tone).
        let sr = 44_100.0;
        let run = |mid_db: f32| {
            let mut state = State::default();
            let params =
                Params { low_db: 0.0, mid_freq_hz: 800.0, mid_q: 0.5, mid_db, high_db: 0.0 };
            let n = sr as usize;
            let mut peak = 0.0_f32;
            for i in 0..n {
                let input = (std::f32::consts::TAU * 800.0 * i as f32 / sr).sin();
                let out = process(input, &mut state, &params, sr);
                peak = peak.max(out.abs());
            }
            peak
        };
        let boosted = run(12.0);
        let cut = run(-12.0);
        assert!(boosted > cut * 2.5, "mid boost should far exceed mid cut: {boosted} vs {cut}");
    }

    #[test]
    fn unity_gain_when_silent() {
        let mut state = State::default();
        let params =
            Params { low_db: 12.0, mid_freq_hz: 800.0, mid_q: 0.6, mid_db: 12.0, high_db: 12.0 };
        let out = process(0.0, &mut state, &params, 44_100.0);
        assert!(out.abs() < 1e-6, "silence in, silence out");
    }
}
