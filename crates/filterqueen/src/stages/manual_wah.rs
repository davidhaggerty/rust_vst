//! Manual wah stage.
//!
//! A single SVF band pass whose cutoff is set directly by the rocker
//! position (`rock`, 0..1 -> 250..2.5 kHz) — the "pedal parked at an
//! angle" sound. Resonance shapes the peak; a little dry blends in for the
//! vocal "cocked wah" character.

use pedal_shared::{svf_process, tone_to_cutoff, SvfMode, SvfState};

/// Per-channel state.
#[derive(Clone, Default)]
pub struct State {
    pub svf: SvfState,
}

/// Immutable per-sample parameters.
pub struct Params {
    /// Rocker position 0..1.
    pub rock: f32,
    /// Resonance 0..1.
    pub q: f32,
    /// Dry/wet blend 0..1.
    pub mix: f32,
}

/// Cutoff for a rocker position (shared with the UI).
pub fn cutoff_for(rock: f32, sr: f32) -> f32 {
    tone_to_cutoff(rock, 250.0, 2500.0).max(40.0).min(sr * 0.45)
}

/// Process one sample.
pub fn process(input: f32, state: &mut State, params: &Params, sample_rate: f32) -> f32 {
    let sr = sample_rate.max(1.0);
    let cutoff = cutoff_for(params.rock, sr);
    let wet = svf_process(input, &mut state.svf, cutoff, params.q, SvfMode::BandPass, sr);
    let mix = params.mix.clamp(0.0, 1.0);
    input * (1.0 - mix) + wet * mix
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rock_sweeps_the_cutoff() {
        assert!(cutoff_for(0.0, 44_100.0) < cutoff_for(1.0, 44_100.0));
        assert!((cutoff_for(0.0, 44_100.0) - 250.0).abs() < 1.0, "heel = 250 Hz");
        assert!((cutoff_for(1.0, 44_100.0) - 2500.0).abs() < 1.0, "toe = 2.5 kHz");
    }

    #[test]
    fn parked_cutoff_shapes_the_tone() {
        // A 1 kHz tone with the rocker at 1 kHz should be louder than with
        // the rocker parked far away.
        let sr = 44_100.0;
        let run = |rock: f32| {
            let mut state = State::default();
            let p = Params { rock, q: 0.6, mix: 1.0 };
            let n = (0.3 * sr) as usize;
            let mut peak = 0.0_f32;
            for i in 0..n {
                let input = (std::f32::consts::TAU * 1000.0 * i as f32 / sr).sin();
                let out = process(input, &mut state, &p, sr);
                peak = peak.max(out.abs());
            }
            peak
        };
        // rock for ~1 kHz is between 0.4 (cutoff ~ 715 Hz) and 0.5 (~1.16k);
        // use 0.45 (approx 970 Hz) for on-tone and 0.05 (approx 290 Hz) for off.
        let on = run(0.45);
        let off = run(0.05);
        assert!(on > off * 1.3, "on-tone {on} should exceed off-tone {off}");
    }
}
