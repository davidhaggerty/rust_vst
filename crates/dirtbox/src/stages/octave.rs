//! Octave fuzz stage (Octavia school).
//!
//! The signal is hard-clipped into a fuzz, then full-wave rectified to
//! generate an octave-up (rectification doubles the fundamental), which is
//! blended back with the dry fuzz by the `octave` knob. A small DC-blocking
//! HP keeps the rectifier's DC out of the mix.

use pedal_shared::{fast_tanh, one_pole_hp};

/// Per-channel state.
#[derive(Clone, Default)]
pub struct State {
    pub hp_in: f32,
    pub hp_out: f32,
    pub tone_in: f32,
}

/// Immutable per-sample parameters.
pub struct Params {
    /// Fuzz amount 0..1.
    pub fuzz: f32,
    /// Octave-up blend 0..1.
    pub octave: f32,
    /// Tone 0..1 (LP on the fuzz path).
    pub tone: f32,
}

/// Process one sample.
pub fn process(input: f32, state: &mut State, params: &Params, sample_rate: f32) -> f32 {
    let sr = sample_rate.max(1.0);
    let fuzz = params.fuzz.clamp(0.0, 1.0);

    // Hard fuzz: two tanh stages with a hot gain.
    let gain = 1.0 + fuzz * 40.0;
    let s1 = fast_tanh(input * gain);
    let s2 = fast_tanh(s1 * gain * 0.5);
    let fuzzed = s2;

    // Octave-up via full-wave rectification of the *input* (a rectified sine
    // has a strong 2x fundamental), DC-blocked. Rectifying the already-square
    // fuzz would collapse into sparse pulses instead of a clean octave.
    let octave_sig = one_pole_hp(input.abs(), &mut state.hp_in, &mut state.hp_out, 60.0, sr);

    // Tone: LP on the fuzz path (two one-pole states via one_pole_lp? we
    // reuse the HP pair's second slot by treating it as a generic one-pole
    // through the shared helper's pair — instead use a simple inline LP).
    let cutoff = 600.0 + params.tone * 6_000.0;
    let alpha = (-2.0 * std::f32::consts::PI * cutoff / sr).exp();
    let lp = fuzzed * (1.0 - alpha) + state.tone_in * alpha;
    state.tone_in = lp;

    // Blend fuzz with the octave-up.
    let oct = params.octave.clamp(0.0, 1.0);
    lp * (1.0 - oct) + octave_sig * oct * 1.5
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
    fn octave_blend_doubles_the_frequency() {
        // 440 Hz in: pure fuzz keeps ~440, full octave blend doubles it.
        let sr = 44_100.0;
        let run = |octave: f32| {
            let mut state = State::default();
            let n = (0.5 * sr) as usize;
            let mut out = vec![0.0_f32; n];
            for (i, sample) in out.iter_mut().enumerate() {
                let input = 0.5 * (std::f32::consts::TAU * 440.0 * i as f32 / sr).sin();
                *sample = process(input, &mut state, &Params { fuzz: 1.0, octave, tone: 1.0 }, sr);
            }
            crossings(&out, n / 3, n, sr)
        };
        let fuzz_only = run(0.0);
        let octave_full = run(1.0);
        assert!(
            (fuzz_only - 880.0).abs() / 880.0 < 0.15,
            "fuzz should keep ~440 Hz (880 crossings/s), got {fuzz_only}"
        );
        assert!(
            (octave_full - 1760.0).abs() / 1760.0 < 0.2,
            "full octave blend should give ~880 Hz (1760 crossings/s), got {octave_full}"
        );
    }

    #[test]
    fn silence_stays_silent() {
        let mut state = State::default();
        for _ in 0..4410 {
            let out =
                process(0.0, &mut state, &Params { fuzz: 0.8, octave: 0.5, tone: 0.5 }, 44_100.0);
            assert!(out.abs() < 1e-6, "silence in, silence out");
        }
    }
}
