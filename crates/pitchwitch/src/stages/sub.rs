//! Sub-octave generator stage (OC-2 school).
//!
//! A zero-crossing frequency divider halves the fundamental: a flip-flop
//! toggles on every rising crossing, producing a square wave one octave
//! down, which is low-passed into a fat sine-ish sub. An envelope gate keeps
//! the sub from droning between notes, and the blend mixes it under the dry.

use pedal_shared::one_pole_lp;

pub const DEFAULT_TONE: f32 = 0.5;

/// Per-channel state.
#[derive(Clone)]
pub struct State {
    pub prev_sign: bool,
    /// The divider flip-flop; must start nonzero (-0.0 == 0.0 never toggles).
    pub flip: f32,
    pub lp_state: f32,
    pub env: f32,
}

impl Default for State {
    fn default() -> Self {
        Self { prev_sign: true, flip: 1.0, lp_state: 0.0, env: 0.0 }
    }
}

/// Immutable per-sample parameters.
pub struct Params {
    /// Sub blend 0..1.
    pub blend: f32,
    /// Sub tone 0..1 (darker at 0).
    pub tone: f32,
}

/// Process one sample.
pub fn process(input: f32, state: &mut State, params: &Params, sample_rate: f32) -> f32 {
    let sr = sample_rate.max(1.0);

    // Envelope (fast attack, slow release) for the gate.
    let peak = input.abs();
    let alpha = if peak > state.env { 0.01 } else { 0.0005 };
    state.env += (peak - state.env) * alpha;

    // Frequency divider: toggle on every rising zero crossing.
    let sign = input >= 0.0;
    if sign && !state.prev_sign {
        state.flip = -state.flip;
    }
    state.prev_sign = sign;
    let sub_square = state.flip;

    // Shape the sub: LP into a fat low wave.
    let cutoff = 120.0 + params.tone * 400.0;
    state.lp_state = one_pole_lp(sub_square, state.lp_state, cutoff, sr);
    let sub = state.lp_state * 0.7;

    // Gate: only blend the sub while there is a note.
    let gate = (state.env * 8.0).min(1.0);
    let blend = params.blend.clamp(0.0, 1.0);

    input * (1.0 - blend) + sub * blend * gate
}

#[cfg(test)]
mod tests {
    use super::*;

    fn crossings(buf: &[f32], from: usize, to: usize, sr: f32) -> f32 {
        let mut count = 0.0_f32;
        let mut prev = buf[from];
        for &s in &buf[from + 1..to] {
            if (prev <= 0.0 && s > 0.0) || (prev >= 0.0 && s < 0.0) {
                count += 1.0;
            }
            prev = s;
        }
        count / ((to - from) as f32 / sr)
    }

    #[test]
    fn sub_halves_the_frequency() {
        // 440 Hz in: with the blend fully on, the dominant content is the
        // ~220 Hz sub (440 crossings/s).
        let sr = 44_100.0;
        let mut state = State::default();
        let n = (1.0 * sr) as usize;
        let mut out = vec![0.0_f32; n];
        for (i, sample) in out.iter_mut().enumerate() {
            let input = 0.5 * (std::f32::consts::TAU * 440.0 * i as f32 / sr).sin();
            *sample = process(input, &mut state, &Params { blend: 1.0, tone: 0.5 }, sr);
        }
        let hz = crossings(&out, n / 3, n, sr);
        assert!(
            (hz - 440.0).abs() / 440.0 < 0.15,
            "the sub should sit near 220 Hz (440 crossings/s), got {hz}"
        );
    }

    #[test]
    fn zero_blend_is_passthrough() {
        let mut state = State::default();
        let input = 0.3;
        let out = process(input, &mut state, &Params { blend: 0.0, tone: 0.5 }, 44_100.0);
        assert!((out - input).abs() < 1e-5, "blend 0 passes through");
    }

    #[test]
    fn silence_stays_silent() {
        let mut state = State::default();
        for _ in 0..4410 {
            let out = process(0.0, &mut state, &Params { blend: 1.0, tone: 0.5 }, 44_100.0);
            assert!(out.abs() < 1e-6, "silence in, silence out");
        }
    }
}
