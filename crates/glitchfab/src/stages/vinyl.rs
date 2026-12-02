//! Vinyl crackle & rumble stage.
//!
//! Generates the two signatures of a worn record: sparse broadband
//! "crackle" pops (deterministic noise impulses at a user rate) and a slow
//! low-frequency "rumble" (LP-filtered noise), both blended over the dry
//! signal. A gentle high-end rolloff adds the vinyl tone.

use pedal_shared::one_pole_lp;

pub const DEFAULT_CRACKLE: f32 = 0.5;
pub const DEFAULT_RUMBLE: f32 = 0.3;
pub const DEFAULT_TONE: f32 = 0.5;

/// Per-channel state.
#[derive(Clone, Default)]
pub struct State {
    pub rng: u32,
    pub crackle_timer: f32,
    pub crackle_decay: f32,
    pub rumble_state: f32,
    pub tone_state: f32,
}

/// Immutable per-sample parameters.
pub struct Params {
    /// Crackle amount 0..1.
    pub crackle: f32,
    /// Rumble amount 0..1.
    pub rumble: f32,
    /// Vinyl tone 0..1 (darker at 0).
    pub tone: f32,
}

/// Deterministic noise in [-1, 1].
fn noise(rng: &mut u32) -> f32 {
    *rng = rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
    // 24 bits, so the divisor is 2^24 - 1. Dividing by 2^23 - 1 instead gave
    // [-1, 3] with a mean of +1.0, and the rumble low-pass passes DC straight
    // through — that offset was audible as a constant shift in the output.
    ((*rng >> 8) as f32 / 16_777_215.0) * 2.0 - 1.0
}

/// Process one sample.
pub fn process(input: f32, state: &mut State, params: &Params, sample_rate: f32) -> f32 {
    let sr = sample_rate.max(1.0);

    // Crackle: random pops whose rate and size follow the crackle knob.
    let crackle = params.crackle.clamp(0.0, 1.0);
    state.crackle_timer -= 1.0;
    if state.crackle_timer <= 0.0 {
        // A pop: sharp noise burst that decays fast.
        state.crackle_decay = noise(&mut state.rng).abs() * crackle * 0.9;
        // Next pop in 0.1..1.2 s (scaled by the amount).
        let gap = lerp_v(1.2, 0.1, crackle) * sr;
        state.crackle_timer = gap * (0.5 + noise(&mut state.rng).abs() * 0.5);
    }
    let crackle_out = state.crackle_decay;
    state.crackle_decay *= 0.985; // fast decay

    // Rumble: LP-filtered slow noise.
    let rumble_noise = noise(&mut state.rng) * params.rumble.clamp(0.0, 1.0) * 0.4;
    state.rumble_state = one_pole_lp(rumble_noise, state.rumble_state, 45.0, sr);
    let rumble_out = state.rumble_state;

    // Vinyl tone rolloff on the dry.
    let cutoff = 4_000.0 + params.tone * 8_000.0;
    state.tone_state = one_pole_lp(input, state.tone_state, cutoff, sr);
    let dry = state.tone_state;

    dry + crackle_out + rumble_out
}

#[inline]
fn lerp_v(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(crackle: f32, rumble: f32, tone: f32) -> Params {
        Params { crackle, rumble, tone }
    }

    #[test]
    fn rumble_does_not_offset_the_output() {
        // The rumble path low-passes noise, and a one-pole low-pass passes DC
        // straight through — so any DC bias in the noise source becomes a
        // constant offset on the whole output (and eats headroom, and thumps
        // when the plugin is bypassed).
        let sr = 44_100.0;
        let mut state = State::default();
        let n = sr as usize;
        let mut sum = 0.0f32;
        for _ in 0..n {
            sum += process(0.0, &mut state, &params(1.0, 1.0, 0.5), sr);
        }
        let mean = sum / n as f32;
        assert!(mean.abs() < 0.02, "vinyl output carries a DC offset of {mean}");
    }

    #[test]
    fn noise_source_is_centered_and_bounded() {
        let mut rng = 0x0BAD_F00D_u32;
        let mut sum = 0.0f32;
        let n = 8_192;
        for _ in 0..n {
            let sample = noise(&mut rng);
            assert!((-1.0..=1.0).contains(&sample), "noise() out of range: {sample}");
            sum += sample;
        }
        let mean = sum / n as f32;
        assert!(mean.abs() < 0.03, "noise() has a DC bias of {mean}");
    }

    #[test]
    fn zero_effects_are_dry() {
        let mut state = State::default();
        // Warm up the tone filter, then check a steady input passes.
        for _ in 0..100 {
            process(0.3, &mut state, &params(0.0, 0.0, 1.0), 44_100.0);
        }
        let input = 0.3;
        let out = process(input, &mut state, &params(0.0, 0.0, 1.0), 44_100.0);
        assert!((out - input).abs() < 1e-3, "no effects, got {out}");
    }

    #[test]
    fn crackle_adds_pops() {
        let sr = 44_100.0;
        let mut state = State::default();
        let n = (2.0 * sr) as usize;
        let mut pops = 0_usize;
        for _ in 0..n {
            let out = process(0.0, &mut state, &params(1.0, 0.0, 1.0), sr);
            if out.abs() > 0.05 {
                pops += 1;
            }
        }
        assert!(pops > 50, "crackle should add many pops, got {pops}");
    }

    #[test]
    fn silence_stays_silent_without_effects() {
        let mut state = State::default();
        for _ in 0..4410 {
            let out = process(0.0, &mut state, &params(0.0, 0.0, 1.0), 44_100.0);
            assert!(out.abs() < 1e-6, "silence in, silence out");
        }
    }
}
