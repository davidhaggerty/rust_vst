//! Dual-voice harmonizer stage.
//!
//! Two independent dual-voice crossfaded pitch shifters (the windowed ring
//! read used by OverTone, kept here so HarmoDuo is self-contained) run in
//! parallel at two shift ratios, each with its own level. The result is a
//! two-part harmony stacked on the input — thirds and fifths, octaves, or
//! any pair of intervals.

use pedal_shared::{rate_samples_pow2, read_ring, TUNING_RATE};

pub const BUFFER_SIZE: usize = 8192; // power of two

pub const DEFAULT_SHIFT_B_ST: f32 = 7.0;
pub const DEFAULT_LEVEL_A: f32 = 0.5;
pub const DEFAULT_LEVEL_B: f32 = 0.5;
pub const DEFAULT_MIX: f32 = 0.6;

/// One shifter voice.
#[derive(Clone)]
pub struct Voice {
    pub buffer: Vec<f32>,
    pub write_idx: usize,
    pub d0: f32,
    pub d1: f32,
}

impl Voice {
    /// One voice at `sample_rate`; the ring is a duration, so the window is
    /// the same length in milliseconds at every rate.
    pub fn new(sample_rate: f32) -> Self {
        let len = rate_samples_pow2(BUFFER_SIZE, sample_rate);
        let period = len as f32 * 0.5;
        Self { buffer: vec![0.0; len], write_idx: 0, d0: period * 0.25, d1: period * 0.75 }
    }
}

impl Default for Voice {
    fn default() -> Self {
        Self::new(TUNING_RATE)
    }
}

/// Per-channel state: two voices.
#[derive(Clone, Default)]
pub struct State {
    pub voice_a: Voice,
    pub voice_b: Voice,
}

impl State {
    /// State for `sample_rate`.
    pub fn new(sample_rate: f32) -> Self {
        Self { voice_a: Voice::new(sample_rate), voice_b: Voice::new(sample_rate) }
    }
}

/// Immutable per-sample parameters.
pub struct Params {
    /// Voice A shift in semitones.
    pub shift_a_st: f32,
    /// Voice B shift in semitones.
    pub shift_b_st: f32,
    /// Voice A level 0..1.
    pub level_a: f32,
    /// Voice B level 0..1.
    pub level_b: f32,
}

/// Semitones to ratio.
#[inline]
pub fn ratio_from_st(shift_st: f32) -> f32 {
    2.0_f32.powf(shift_st / 12.0)
}

/// Shift one sample through a voice.
fn shift_voice(input: f32, voice: &mut Voice, ratio: f32) -> f32 {
    let mask = voice.buffer.len() - 1;
    let period = voice.buffer.len() as f32 * 0.5;
    voice.buffer[voice.write_idx] = input;
    voice.write_idx = (voice.write_idx + 1) & mask;
    let w = voice.write_idx as f32;

    let step = 1.0 - ratio;
    voice.d0 += step;
    voice.d1 += step;
    if voice.d0 >= period {
        voice.d0 -= period;
        voice.d1 -= period;
    } else if voice.d0 < 0.0 {
        voice.d0 += period;
        voice.d1 += period;
    }

    let win = |d: f32| (std::f32::consts::PI * (d / period).clamp(0.0, 1.0)).sin().powi(2);
    let out0 = read_ring(&voice.buffer, w - voice.d0) * win(voice.d0);
    let out1 = read_ring(&voice.buffer, w - voice.d1) * win(voice.d1);
    (out0 + out1) * 0.5
}

/// Process one sample.
pub fn process(input: f32, state: &mut State, params: &Params) -> f32 {
    let a = shift_voice(input, &mut state.voice_a, ratio_from_st(params.shift_a_st));
    let b = shift_voice(input, &mut state.voice_b, ratio_from_st(params.shift_b_st));
    a * params.level_a.clamp(0.0, 1.0) + b * params.level_b.clamp(0.0, 1.0)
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
    fn each_voice_lands_on_its_interval() {
        let sr = 44_100.0;
        // Voice A alone (+4 st -> x1.26 -> 554 Hz; 1108 crossings/s).
        let run = |shift_a: f32, level_a: f32, shift_b: f32, level_b: f32| {
            let mut state = State::default();
            let n = (0.8 * sr) as usize;
            let mut out = vec![0.0_f32; n];
            for (i, sample) in out.iter_mut().enumerate() {
                let input = (std::f32::consts::TAU * 440.0 * i as f32 / sr).sin();
                *sample = process(
                    input,
                    &mut state,
                    &Params { shift_a_st: shift_a, shift_b_st: shift_b, level_a, level_b },
                );
            }
            crossings(&out, n / 3, n, sr)
        };
        let a_only = run(4.0, 1.0, 7.0, 0.0);
        let b_only = run(4.0, 0.0, 7.0, 1.0);
        assert!(
            (a_only - 1108.0).abs() / 1108.0 < 0.08,
            "voice A (+4 st) should land near 554 Hz, got {a_only} crossings/s"
        );
        assert!(
            (b_only - 1316.0).abs() / 1316.0 < 0.08,
            "voice B (+7 st) should land near 658 Hz, got {b_only} crossings/s"
        );
    }

    #[test]
    fn ratio_mapping_is_musical() {
        assert!((ratio_from_st(12.0) - 2.0).abs() < 1e-4);
        assert!((ratio_from_st(0.0) - 1.0).abs() < 1e-4);
        assert!((ratio_from_st(-12.0) - 0.5).abs() < 1e-4);
    }
}
