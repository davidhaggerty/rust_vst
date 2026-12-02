//! Tilt EQ stage.
//!
//! One knob pivots the spectrum around a crossover: at -1 the lows are
//! lifted and the highs cut; at +1 the reverse; at 0 the pedal is flat. The
//! crossover is a single one-pole LP whose output is subtracted for the
//! complementary high path, so `low + high == input` exactly and the tilt
//! never comb-filters.

use pedal_shared::one_pole_lp;

pub const CROSSOVER_HZ: f32 = 900.0;

/// Per-channel state.
#[derive(Clone, Default)]
pub struct State {
    pub low_state: f32,
}

/// Immutable per-sample parameters.
pub struct Params {
    /// Tilt -1..1 (0 = flat).
    pub tilt: f32,
}

/// Process one sample.
pub fn process(input: f32, state: &mut State, params: &Params, sample_rate: f32) -> f32 {
    let sr = sample_rate.max(1.0);
    let low = one_pole_lp(input, state.low_state, CROSSOVER_HZ, sr);
    state.low_state = low;
    let high = input - low;

    let t = params.tilt.clamp(-1.0, 1.0);
    // Normalized tilt: unity at t = 0, ~unity at the extremes too.
    let norm = 1.0 / (1.0 + t.abs());
    (low * (1.0 - t) + high * (1.0 + t)) * norm
}

/// Small-signal gain of the dry/wet blend, before box level and limiting.
pub(crate) fn response_db(hz: f32, tilt: f32, mix: f32, sample_rate: f32) -> f32 {
    let sr = sample_rate.max(1.0);
    let angle = std::f32::consts::TAU * hz / sr;
    let a = (-std::f32::consts::TAU * CROSSOVER_HZ / sr).exp();
    let (sin, cos) = angle.sin_cos();
    // H = (1 - a) / (1 - a z^-1); the high path is 1 - H.
    let t = tilt.clamp(-1.0, 1.0);
    let mix = mix.clamp(0.0, 1.0);
    let wet_norm = mix / (1.0 + t.abs());
    let direct = (1.0 - mix) + wet_norm * (1.0 + t);
    let low = -2.0 * t * wet_norm * (1.0 - a);
    let re = 1.0 - a * cos;
    let im = a * sin;
    let magnitude = (direct * re + low).hypot(direct * im) / re.hypot(im);
    20.0 * magnitude.max(1e-6).log10()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_matches_rendered_sines() {
        let sr = 48_000.0;
        for hz in [50.0, 900.0, 10_000.0] {
            assert!(response_db(hz, 0.0, 1.0, sr).abs() < 1e-5);
            assert!(response_db(hz, 1.0, 0.0, sr).abs() < 1e-5);
            for (tilt, mix) in [(-1.0, 1.0), (1.0, 1.0), (0.6, 0.65)] {
                let mut state = State::default();
                let mut input_energy = 0.0;
                let mut output_energy = 0.0;
                for i in 0..9_600 {
                    let x = (std::f32::consts::TAU * hz * i as f32 / sr).sin();
                    let wet = process(x, &mut state, &Params { tilt }, sr);
                    if i >= 4_800 {
                        let mixed = pedal_shared::lerp(x, wet, mix);
                        input_energy += x * x;
                        output_energy += mixed * mixed;
                    }
                }
                let measured = 10.0 * (output_energy / input_energy).log10();
                let predicted = response_db(hz, tilt, mix, sr);
                assert!((measured - predicted).abs() < 0.01, "{hz} Hz: {measured} vs {predicted}");
            }
        }
    }

    #[test]
    fn flat_passes_through() {
        let mut state = State::default();
        let input = 0.4;
        let out = process(input, &mut state, &Params { tilt: 0.0 }, 44_100.0);
        // low + high == input exactly, and norm = 1 at t = 0.
        assert!((out - input).abs() < 1e-5, "flat must pass through, got {out}");
    }

    #[test]
    fn tilt_lifts_the_matching_side() {
        // A 6 kHz tone is louder through tilt +1 (highs up) than tilt -1.
        let sr = 44_100.0;
        let run = |tilt: f32| {
            let mut state = State::default();
            let n = (0.2 * sr) as usize;
            let mut peak = 0.0_f32;
            for i in 0..n {
                let input = (std::f32::consts::TAU * 6000.0 * i as f32 / sr).sin();
                let out = process(input, &mut state, &Params { tilt }, sr);
                peak = peak.max(out.abs());
            }
            peak
        };
        let highs = run(1.0);
        let lows = run(-1.0);
        assert!(highs > lows * 2.0, "highs should win at +1: {highs} vs {lows}");
    }

    #[test]
    fn tilt_at_extremes_is_normalized() {
        // Even at the extremes the output stays bounded (~unity max).
        let sr = 44_100.0;
        let mut state = State::default();
        let mut peak = 0.0_f32;
        for _ in 0..sr as usize {
            let input = 1.0; // DC-ish: low passes fully, high = 0
            let out = process(input, &mut state, &Params { tilt: -1.0 }, sr);
            peak = peak.max(out.abs());
        }
        assert!(peak <= 1.0 + 1e-4, "tilt -1 with DC should be ~1, got {peak}");
    }
}
