//! Formant / vowel filter stage.
//!
//! Three parallel SVF band passes sit on the classic vowel formant
//! frequencies (F1/F2/F3). A `vowel` position (0..1) interpolates between
//! five vowel presets (A E I O U) so the filter "speaks" — the talkbox /
//! formant-filter trick. A slow `morph` LFO nudges the vowel position for the
//! automatic talking motion, and a pre-drive adds the grittier
//! "mouth-on-the-amp" texture.

use pedal_shared::{
    fast_tanh, lerp, lfo_process, svf_process, LfoParams, LfoShape, LfoState, SvfMode, SvfState,
};

pub const DEFAULT_MORPH: f32 = 0.35;

/// Vowel presets: (F1, F2, F3) in Hz.
const FORMANT_PRESETS: [[f32; 3]; 5] = [
    [700.0, 1150.0, 2450.0], // A
    [450.0, 2200.0, 2800.0], // E
    [300.0, 2300.0, 2900.0], // I
    [450.0, 750.0, 2600.0],  // O
    [320.0, 900.0, 2300.0],  // U
];

/// Per-channel state.
#[derive(Clone, Default)]
pub struct State {
    pub formants: [SvfState; 3],
    pub lfo: LfoState,
}

/// Immutable per-sample parameters.
pub struct Params {
    /// Vowel position 0..1.
    pub vowel: f32,
    /// Formant width/resonance 0..1.
    pub q: f32,
    /// Morph LFO amount 0..1.
    pub morph: f32,
    /// Pre-drive 0..1.
    pub drive: f32,
    /// Dry/wet blend 0..1.
    pub mix: f32,
}

/// Interpolated formant frequencies for a vowel position in [0, 1].
pub fn vowel_formants(vowel: f32) -> [f32; 3] {
    let v = vowel.clamp(0.0, 1.0) * 4.0;
    if v >= 4.0 {
        return FORMANT_PRESETS[4]; // the "U" endpoint
    }
    let i = v.floor() as usize;
    let frac = v - v.floor();
    [
        lerp(FORMANT_PRESETS[i][0], FORMANT_PRESETS[i + 1][0], frac),
        lerp(FORMANT_PRESETS[i][1], FORMANT_PRESETS[i + 1][1], frac),
        lerp(FORMANT_PRESETS[i][2], FORMANT_PRESETS[i + 1][2], frac),
    ]
}

/// Process one sample.
pub fn process(input: f32, state: &mut State, params: &Params, sample_rate: f32) -> f32 {
    let sr = sample_rate.max(1.0);

    // Morph LFO nudges the vowel position around its base.
    let lfo = lfo_process(
        &mut state.lfo,
        &LfoParams { rate_hz: 0.5, shape: LfoShape::Sine, free_run: true, smooth_time_s: 0.1 },
        sr,
    );
    let vowel = (params.vowel + lfo * params.morph.clamp(0.0, 1.0) * 0.35).clamp(0.0, 1.0);

    // Pre-drive (talkbox grit, clean at 0).
    let driven = if params.drive > 0.001 {
        let g = 1.0 + params.drive * 3.0;
        lerp(input, fast_tanh(input * g), params.drive)
    } else {
        input
    };

    let [f1, f2, f3] = vowel_formants(vowel);
    let q = params.q.clamp(0.0, 1.0);
    let s1 = svf_process(driven, &mut state.formants[0], f1, q, SvfMode::BandPass, sr);
    let s2 = svf_process(driven, &mut state.formants[1], f2, q, SvfMode::BandPass, sr);
    let s3 = svf_process(driven, &mut state.formants[2], f3, q, SvfMode::BandPass, sr);
    let wet = s1 + s2 + s3;

    // Dry/wet blend; keep a little dry so the formants "sit on" the sound.
    let mix = params.mix.clamp(0.0, 1.0);
    driven * (1.0 - mix) + wet * mix
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vowel_positions_interpolate_presets() {
        // v=0 is exactly the "A" preset; v=1 is exactly "U".
        let a = vowel_formants(0.0);
        assert!((a[0] - 700.0).abs() < 1.0, "A F1 should be 700, got {}", a[0]);
        let u = vowel_formants(1.0);
        assert!((u[0] - 320.0).abs() < 1.0, "U F1 should be 320, got {}", u[0]);
        // The midpoint between A and E sits between their F2s.
        let mid = vowel_formants(0.125);
        assert!(
            mid[1] > 1150.0 && mid[1] < 2200.0,
            "mid A/E F2 should interpolate, got {}",
            mid[1]
        );
    }

    #[test]
    fn silence_stays_silent() {
        let mut state = State::default();
        let params = Params { vowel: 0.3, q: 0.55, morph: 0.35, drive: 0.25, mix: 0.8 };
        for _ in 0..4410 {
            let out = process(0.0, &mut state, &params, 44_100.0);
            assert!(out.abs() < 1e-6, "silence in, silence out");
        }
    }

    #[test]
    fn formants_boost_their_bands() {
        // A 700 Hz tone is much louder with the "A" vowel (F1 = 700) than
        // with the "U" vowel (F1 = 320).
        let sr = 44_100.0;
        let run = |vowel: f32| {
            let mut state = State::default();
            let params = Params { vowel, q: 0.6, morph: 0.0, drive: 0.0, mix: 1.0 };
            let n = (0.3 * sr) as usize;
            let mut peak = 0.0_f32;
            for i in 0..n {
                let input = (std::f32::consts::TAU * 700.0 * i as f32 / sr).sin();
                let out = process(input, &mut state, &params, sr);
                peak = peak.max(out.abs());
            }
            peak
        };
        let a_peak = run(0.0);
        let u_peak = run(1.0);
        assert!(
            a_peak > u_peak * 1.3,
            "'A' should pass 700 Hz louder than 'U': {a_peak} vs {u_peak}"
        );
    }
}
