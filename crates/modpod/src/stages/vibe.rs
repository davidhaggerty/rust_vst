//! UniVibe-style stage.
//!
//! Four series allpasses (the classic shallow phaser chain) swept by a slow
//! LFO. The `blend` knob moves between the dry-combined phaser sound (0) and
//! the wet-only allpass vibrato (1) — the two voices of the original unit.
//! The allpass chain is unity-gain, so pitch is preserved on both paths.

use pedal_shared::{lfo_process, LfoParams, LfoShape, LfoState};

pub const STAGES: usize = 4;
pub const DEFAULT_BLEND: f32 = 0.4;

/// Per-channel state.
#[derive(Clone, Default)]
pub struct State {
    pub lfo: LfoState,
    /// Allpass memories (x and y per stage).
    pub x: [f32; STAGES],
    pub y: [f32; STAGES],
}

/// Immutable per-sample parameters.
pub struct Params {
    /// LFO rate in Hz.
    pub rate_hz: f32,
    /// Sweep depth 0..1.
    pub depth: f32,
    /// Phase (0) vs vibrato (1) blend.
    pub blend: f32,
    /// Dry/wet blend 0..1.
    pub mix: f32,
}

/// Map a depth + lfo to the allpass coefficient (shared with the UI).
pub fn coeff_for(depth: f32, lfo: f32, sr: f32) -> f32 {
    // Sweep the allpass cutoff between ~250 Hz and ~2.5 kHz.
    let base = 250.0_f32;
    let range = 2.5 * depth.clamp(0.0, 1.0);
    let fc = (base * 2.0_f32.powf(lfo * range)).max(60.0).min(sr * 0.45);
    let g = (std::f32::consts::PI * fc / sr).tan();
    (1.0 - g) / (1.0 + g)
}

/// Process one sample.
pub fn process(input: f32, state: &mut State, params: &Params, sample_rate: f32) -> f32 {
    let sr = sample_rate.max(1.0);

    let lfo = lfo_process(
        &mut state.lfo,
        &LfoParams {
            rate_hz: params.rate_hz,
            shape: LfoShape::Sine,
            free_run: true,
            smooth_time_s: 0.05,
        },
        sr,
    );

    let a = coeff_for(params.depth, lfo, sr);

    // Four series allpasses.
    let mut v = input;
    for i in 0..STAGES {
        let out = -a * v + state.x[i] + a * state.y[i];
        state.x[i] = v;
        state.y[i] = out;
        v = out;
    }
    let shifted = v;

    // Blend: 0 = phaser (dry + shifted), 1 = vibrato (shifted only).
    let blend = params.blend.clamp(0.0, 1.0);
    let combined = input + shifted;
    let wet = lerp_v(combined, shifted, blend);

    let mix = params.mix.clamp(0.0, 1.0);
    input * (1.0 - mix) + wet * mix
}

#[inline]
fn lerp_v(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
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
    fn pitch_is_preserved_on_both_paths() {
        // Both the phaser and vibrato paths are allpass-based: 440 Hz in,
        // 440 Hz out on average.
        let sr = 44_100.0;
        for blend in [0.0_f32, 0.5, 1.0] {
            let mut state = State::default();
            let n = (1.0 * sr) as usize;
            let mut out = vec![0.0_f32; n];
            for (i, sample) in out.iter_mut().enumerate() {
                let input = (std::f32::consts::TAU * 440.0 * i as f32 / sr).sin();
                *sample = process(
                    input,
                    &mut state,
                    &Params { rate_hz: 0.5, depth: 0.7, blend, mix: 1.0 },
                    sr,
                );
            }
            let hz = crossings(&out, n / 3, n, sr);
            assert!(
                (hz - 880.0).abs() / 880.0 < 0.1,
                "blend {blend} should keep ~440 Hz, got {hz}"
            );
        }
    }

    #[test]
    fn depth_zero_is_a_static_allpass() {
        // depth 0 pins the coefficient; the output stays bounded and the
        // average pitch is unchanged.
        let sr = 44_100.0;
        let mut state = State::default();
        let mut peak = 0.0_f32;
        for i in 0..(sr as usize) {
            let input = 0.5 * (std::f32::consts::TAU * 220.0 * i as f32 / sr).sin();
            let out = process(
                input,
                &mut state,
                &Params { rate_hz: 0.5, depth: 0.0, blend: 1.0, mix: 1.0 },
                sr,
            );
            peak = peak.max(out.abs());
        }
        assert!(peak <= 1.0 + 1e-3, "allpasses are unity gain, peak {peak}");
    }

    #[test]
    fn silence_stays_silent() {
        let mut state = State::default();
        for _ in 0..4410 {
            let out = process(
                0.0,
                &mut state,
                &Params { rate_hz: 0.5, depth: 0.7, blend: 0.4, mix: 1.0 },
                44_100.0,
            );
            assert!(out.abs() < 1e-6, "silence in, silence out");
        }
    }
}
