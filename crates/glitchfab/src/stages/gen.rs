//! Noise generator stage.
//!
//! A deterministic white-noise LCG blended with a Paul Kellet pink filter
//! by the `color` knob (0 = white, 1 = pink), plus a level. Useful for
//! setting levels, tuning gates, or adding texture.

use pedal_shared::lerp;

pub const DEFAULT_COLOR: f32 = 0.5;
pub const DEFAULT_LEVEL_DB: f32 = -20.0;

/// Per-channel state.
#[derive(Clone)]
pub struct State {
    pub rng: u32,
    // Paul Kellet pink-filter state.
    pub b0: f32,
    pub b1: f32,
    pub b2: f32,
    pub b3: f32,
    pub b4: f32,
    pub b5: f32,
    pub b6: f32,
}

impl Default for State {
    fn default() -> Self {
        Self { rng: 0x2F6E2B1, b0: 0.0, b1: 0.0, b2: 0.0, b3: 0.0, b4: 0.0, b5: 0.0, b6: 0.0 }
    }
}

/// Immutable per-sample parameters.
pub struct Params {
    /// Color 0..1 (white to pink).
    pub color: f32,
    /// Output level in dB.
    pub level_db: f32,
}

/// White noise in [-1, 1].
fn white(rng: &mut u32) -> f32 {
    *rng = rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
    // 24 bits, so the divisor is 2^24 - 1. Dividing by 2^23 - 1 instead (the
    // shape this had) gave [-1, 3] with a mean of +1.0: a full-scale DC bias
    // that showed up as an offset in the Noise mode's output.
    ((*rng >> 8) as f32 / 16_777_215.0) * 2.0 - 1.0
}

/// Paul Kellet pink noise (-3 dB/oct).
fn pink(state: &mut State) -> f32 {
    let w = white(&mut state.rng);
    state.b0 = 0.99886 * state.b0 + w * 0.0555179;
    state.b1 = 0.99332 * state.b1 + w * 0.0750759;
    state.b2 = 0.96900 * state.b2 + w * 0.153852;
    state.b3 = 0.86650 * state.b3 + w * 0.3104856;
    state.b4 = 0.55000 * state.b4 + w * 0.5329522;
    state.b5 = -0.7616 * state.b5 - w * 0.0168980;
    let out =
        state.b0 + state.b1 + state.b2 + state.b3 + state.b4 + state.b5 + state.b6 + w * 0.5362;
    state.b6 = w * 0.115926;
    // Normalized to the white source's RMS (uniform [-1, 1] is 1/sqrt(3) =
    // 0.577), so the Color knob shifts timbre instead of level. The raw Kellet
    // sum sits ~9 dB below white; this constant is that difference.
    out * 0.315
}

/// Process one sample (input is ignored — this is a generator).
pub fn process(_input: f32, state: &mut State, params: &Params) -> f32 {
    let color = params.color.clamp(0.0, 1.0);
    let w = white(&mut state.rng);
    let p = pink(state);
    let sample = lerp(w, p, color);
    sample * pedal_shared::db_to_gain(params.level_db)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(color: f32, level: f32) -> Params {
        Params { color, level_db: level }
    }

    #[test]
    fn white_noise_is_centered_and_bounded() {
        // A random source that spans [-1, 3] with a mean of +1.0 is not white
        // noise, it is noise plus a full-scale DC bias — which the Noise mode
        // then put straight into the output.
        let mut rng = 0x9E37_79B9_u32;
        let mut sum = 0.0f32;
        let n = 8_192;
        for _ in 0..n {
            let sample = white(&mut rng);
            assert!((-1.0..=1.0).contains(&sample), "white() out of range: {sample}");
            sum += sample;
        }
        let mean = sum / n as f32;
        assert!(mean.abs() < 0.03, "white() has a DC bias of {mean}");
    }

    #[test]
    fn color_ends_are_level_matched() {
        // The Color knob blends white into pink. If the two ends are far apart
        // in level, turning the knob reads as a volume change rather than a
        // timbre change.
        let sr = 48_000.0;
        let rms_at = |color: f32| {
            let mut state = State::default();
            let params = params(color, 0.0);
            let n = 48_000;
            let mut energy = 0.0f32;
            for _ in 0..n {
                let out = process(0.0, &mut state, &params);
                energy += out * out;
            }
            (energy / n as f32).sqrt()
        };
        let white = rms_at(0.0);
        let pink = rms_at(1.0);
        let drift_db = 20.0 * (white / pink).log10();
        assert!(
            drift_db.abs() < 4.0,
            "white {white:.3} vs pink {pink:.3} is {drift_db:.1} dB apart — \
             {sr:.0} Hz"
        );
    }

    #[test]
    fn noise_has_energy() {
        let mut state = State::default();
        let n = 4410;
        let mut energy = 0.0_f32;
        for _ in 0..n {
            let out = process(0.0, &mut state, &params(0.5, 0.0));
            energy += out * out;
        }
        let rms = (energy / n as f32).sqrt();
        assert!(rms > 0.05, "noise should have energy, rms {rms}");
    }

    #[test]
    fn pink_has_more_low_frequency_energy() {
        // Pink noise has more low content than white: the RMS of the
        // LP-filtered signal is higher for pink.
        let sr = 44_100.0;
        let lp_rms = |color: f32| {
            let mut state = State::default();
            let n = sr as usize;
            let mut lp = 0.0_f32;
            let mut energy = 0.0_f32;
            for _ in 0..n {
                let out = process(0.0, &mut state, &params(color, 0.0));
                let alpha = (-2.0 * std::f32::consts::PI * 300.0 / sr).exp();
                lp = out * (1.0 - alpha) + lp * alpha;
                energy += lp * lp;
            }
            (energy / n as f32).sqrt()
        };
        let white_low = lp_rms(0.0);
        let pink_low = lp_rms(1.0);
        assert!(
            pink_low > white_low * 1.2,
            "pink should have more low energy: {pink_low} vs {white_low}"
        );
    }
}
