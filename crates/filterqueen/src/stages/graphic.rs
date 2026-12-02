//! 6-band graphic EQ stage.
//!
//! Six parallel SVF band passes at fixed frequencies (100..3.2 kHz, one octave
//! apart) summed back onto the dry signal. Each band gain uses the same
//! db_to_gain(g) - 1 centering as the SpectraQ EQ, so 0 dB adds nothing and
//! the pedal is a perfect pass-through at the flat setting. The SVF is
//! unconditionally stable even at extreme boosts.

use pedal_shared::{db_to_gain, svf_process, SvfMode, SvfState};

/// Fixed band center frequencies (octave-spaced).
pub const BAND_FREQS: [f32; 6] = [100.0, 200.0, 400.0, 800.0, 1600.0, 3200.0];

/// Per-channel state: one SVF per band.
#[derive(Clone, Default)]
pub struct State {
    pub bands: [SvfState; 6],
}

/// Immutable per-sample parameters (six band gains in dB).
pub struct Params {
    pub gains_db: [f32; 6],
}

/// Process one sample.
pub fn process(input: f32, state: &mut State, params: &Params, sample_rate: f32) -> f32 {
    let sr = sample_rate.max(1.0);
    let mut out = input;
    for ((band_state, &freq), &gain) in
        state.bands.iter_mut().zip(BAND_FREQS.iter()).zip(params.gains_db.iter())
    {
        let band = svf_process(input, band_state, freq, 0.5, SvfMode::BandPass, sr);
        out += band * (db_to_gain(gain) - 1.0);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flat_is_passthrough() {
        let mut state = State::default();
        let g = [0.0_f32; 6];
        let input = 0.37;
        let out = process(input, &mut state, &Params { gains_db: g }, 44_100.0);
        assert!((out - input).abs() < 1e-4, "flat EQ must pass through");
    }

    #[test]
    fn boosting_a_band_boosts_its_center() {
        // A 200 Hz tone should get louder when the 200 Hz band is boosted
        // vs cut.
        let sr = 44_100.0;
        let run = |g1: f32| {
            let mut state = State::default();
            let mut gains = [0.0_f32; 6];
            gains[1] = g1; // 200 Hz
            let n = (0.4 * sr) as usize;
            let mut peak = 0.0_f32;
            for i in 0..n {
                let input = (std::f32::consts::TAU * 200.0 * i as f32 / sr).sin();
                let out = process(input, &mut state, &Params { gains_db: gains }, sr);
                peak = peak.max(out.abs());
            }
            peak
        };
        let boosted = run(12.0);
        let cut = run(-12.0);
        assert!(boosted > cut * 1.3, "boost {boosted} should exceed cut {cut}");
    }
}
