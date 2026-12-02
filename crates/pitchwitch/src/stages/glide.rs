//! Pitch glide-up stage.
//!
//! The dual-voice windowed pitch shifter (same core as TailSpin, but the
//! ratio eases *upward* while the bend is engaged): the signal swoops up to
//! `depth` semitones over `rise` seconds and falls back over `fall` — the
//! bottleneck/bend emulation.

use pedal_shared::{rate_samples_pow2, read_ring, TUNING_RATE};

pub const BUFFER_SIZE: usize = 8192; // power of two nominal, at TUNING_RATE

pub const DEFAULT_FALL: f32 = 0.4;

#[derive(Clone)]
pub struct State {
    pub buffer: Vec<f32>,
    pub write_idx: usize,
    pub d0: f32,
    pub d1: f32,
    /// Current ratio (eases toward the target).
    pub ratio: f32,
}

impl State {
    /// State for `sample_rate`; the ring is a duration, so the window — and
    /// therefore the bend's glide and echo time — keeps its length in
    /// milliseconds at every rate.
    pub fn new(sample_rate: f32) -> Self {
        let len = rate_samples_pow2(BUFFER_SIZE, sample_rate);
        let period = len as f32 * 0.5;
        Self {
            buffer: vec![0.0; len],
            write_idx: 0,
            d0: period * 0.25,
            d1: period * 0.75,
            ratio: 1.0,
        }
    }
}

impl Default for State {
    fn default() -> Self {
        Self::new(TUNING_RATE)
    }
}

/// Immutable per-sample parameters.
pub struct Params {
    /// Bend engaged?
    pub bend: bool,
    /// Bend target in semitones (1..12).
    pub bend_st: f32,
    /// Rise time constant in seconds.
    pub rise_s: f32,
    /// Fall time constant in seconds.
    pub fall_s: f32,
}

/// Map rise (0..1) to seconds.
pub fn rise_to_sec(rise: f32) -> f32 {
    rise.clamp(0.0, 1.0) * 2.0 + 0.05
}

/// Map fall (0..1) to seconds.
pub fn fall_to_sec(fall: f32) -> f32 {
    fall.clamp(0.0, 1.0) * 2.0 + 0.05
}

/// Semitones to ratio.
#[inline]
pub fn ratio_from_st(shift_st: f32) -> f32 {
    2.0_f32.powf(shift_st / 12.0)
}

#[inline]
fn window_gain(d: f32, period: f32) -> f32 {
    let phi = (d / period).clamp(0.0, 1.0);
    (std::f32::consts::PI * phi).sin().powi(2)
}

/// Process one sample.
pub fn process(input: f32, state: &mut State, params: &Params, sample_rate: f32) -> f32 {
    let sr = sample_rate.max(1.0);

    let target = if params.bend { ratio_from_st(params.bend_st.clamp(1.0, 12.0)) } else { 1.0 };
    let tau = if params.bend { params.rise_s } else { params.fall_s };
    let alpha = (-1.0 / (sr * tau.max(0.01))).exp();
    state.ratio += (target - state.ratio) * (1.0 - alpha);
    let ratio = state.ratio;

    let mask = state.buffer.len() - 1;
    let period = state.buffer.len() as f32 * 0.5;
    state.buffer[state.write_idx] = input;
    state.write_idx = (state.write_idx + 1) & mask;
    let w = state.write_idx as f32;

    let step = 1.0 - ratio;
    state.d0 += step;
    state.d1 += step;
    if state.d0 >= period {
        state.d0 -= period;
        state.d1 -= period;
    } else if state.d0 < 0.0 {
        state.d0 += period;
        state.d1 += period;
    }

    let out0 = read_ring(&state.buffer, w - state.d0) * window_gain(state.d0, period);
    let out1 = read_ring(&state.buffer, w - state.d1) * window_gain(state.d1, period);
    (out0 + out1) * 0.5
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
    fn idle_preserves_pitch() {
        let sr = 44_100.0;
        let mut state = State::default();
        let n = (0.8 * sr) as usize;
        let mut out = vec![0.0_f32; n];
        for (i, sample) in out.iter_mut().enumerate() {
            let input = (std::f32::consts::TAU * 440.0 * i as f32 / sr).sin();
            *sample = process(
                input,
                &mut state,
                &Params { bend: false, bend_st: 5.0, rise_s: 0.5, fall_s: 0.4 },
                sr,
            );
        }
        let hz = crossings(&out, n / 3, n, sr);
        assert!((hz - 880.0).abs() / 880.0 < 0.08, "idle keeps 440 Hz, got {hz}");
    }

    #[test]
    fn bend_rises_to_the_target() {
        let sr = 44_100.0;
        let mut state = State::default();
        let n = (3.0 * sr) as usize;
        for i in 0..n {
            let input = (std::f32::consts::TAU * 440.0 * i as f32 / sr).sin();
            process(
                input,
                &mut state,
                &Params { bend: true, bend_st: 5.0, rise_s: 0.5, fall_s: 0.4 },
                sr,
            );
        }
        // +5 st -> ratio ~1.335: the ratio should settle within 3%.
        let expected = ratio_from_st(5.0);
        assert!(
            (state.ratio - expected).abs() / expected < 0.03,
            "ratio should settle near {expected}, got {}",
            state.ratio
        );
    }
}
