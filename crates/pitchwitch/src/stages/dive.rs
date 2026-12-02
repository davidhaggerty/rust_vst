//! Pitch-dive / tape-stop stage.
//!
//! Built on the dual-voice crossfaded pitch shifter (the same windowed
//! read-pointer technique used by OverTone, kept here so TailSpin is
//! self-contained). While the dive is engaged the target ratio eases from
//! unity down to `depth` with the `drop` time constant (a slow spin-down);
//! releasing it eases back up with `rise`. The result is the classic
//! Whammy-dive / tape-stop swoop.

use pedal_shared::{rate_samples_pow2, read_ring, TUNING_RATE};

/// Ring buffer size (power of two — required by `read_ring`).
pub const BUFFER_SIZE: usize = 8192;

pub const DEFAULT_DEPTH: f32 = 0.2; // ratio target while diving (0.05..1)
pub const DEFAULT_DROP: f32 = 0.5; // 0..1 -> 0.05..3 s spin-down
pub const DEFAULT_RISE: f32 = 0.4; // 0..1 -> 0.05..2 s recovery

#[derive(Clone)]
pub struct State {
    pub buffer: Vec<f32>,
    pub write_idx: usize,
    /// Voice offsets (kept exactly PERIOD/2 apart so the windows sum to 1).
    pub d0: f32,
    pub d1: f32,
    /// Current pitch ratio (eases toward the target).
    pub ratio: f32,
}

impl State {
    /// State for `sample_rate`; the ring is a duration, so the window — and
    /// therefore the dive's glide and echo time — keeps its length in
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
    /// Dive engaged?
    pub dive: bool,
    /// Target ratio while diving (0.05..1).
    pub depth: f32,
    /// Spin-down time constant in seconds.
    pub drop_s: f32,
    /// Recovery time constant in seconds.
    pub rise_s: f32,
}

/// Map drop (0..1) to seconds.
pub fn drop_to_sec(drop: f32) -> f32 {
    drop.clamp(0.0, 1.0) * 3.0 + 0.05
}

/// Map rise (0..1) to seconds.
pub fn rise_to_sec(rise: f32) -> f32 {
    rise.clamp(0.0, 1.0) * 2.0 + 0.05
}

/// Raised-cosine window: 0 at the wrap points, 1 at the center.
#[inline]
fn window_gain(d: f32, period: f32) -> f32 {
    let phi = (d / period).clamp(0.0, 1.0);
    (std::f32::consts::PI * phi).sin().powi(2)
}

/// Process one sample.
pub fn process(input: f32, state: &mut State, params: &Params, sample_rate: f32) -> f32 {
    let sr = sample_rate.max(1.0);

    // Ease the ratio toward its target with the matching time constant.
    let target = if params.dive { params.depth.clamp(0.05, 1.0) } else { 1.0 };
    let tau = if params.dive { params.drop_s } else { params.rise_s };
    let alpha = (-1.0 / (sr * tau.max(0.01))).exp();
    state.ratio += (target - state.ratio) * (1.0 - alpha);
    let ratio = state.ratio;

    // Dual-voice windowed read at `ratio` (same as the OverTone shifter).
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
        // Dive off: ratio stays 1 -> 440 Hz in, 440 Hz out.
        let sr = 44_100.0;
        let mut state = State::default();
        let n = (1.0 * sr) as usize;
        let mut out = vec![0.0_f32; n];
        for (i, sample) in out.iter_mut().enumerate() {
            let input = (std::f32::consts::TAU * 440.0 * i as f32 / sr).sin();
            *sample = process(
                input,
                &mut state,
                &Params { dive: false, depth: 0.2, drop_s: 0.5, rise_s: 0.4 },
                sr,
            );
        }
        let hz = crossings(&out, n / 4, n, sr);
        assert!((hz - 880.0).abs() / 880.0 < 0.05, "idle should keep 440 Hz, got {hz}");
    }

    #[test]
    fn dive_pulls_pitch_down() {
        // Dive on: ratio eases toward depth = 0.25; after enough time the
        // output pitch should sit near 440 * 0.25 = 110 Hz.
        let sr = 44_100.0;
        let mut state = State::default();
        let n = (4.0 * sr) as usize;
        let mut out = vec![0.0_f32; n];
        for (i, sample) in out.iter_mut().enumerate() {
            let input = (std::f32::consts::TAU * 440.0 * i as f32 / sr).sin();
            *sample = process(
                input,
                &mut state,
                &Params { dive: true, depth: 0.25, drop_s: 0.8, rise_s: 0.4 },
                sr,
            );
        }
        // The ratio eases asymptotically; after 4 s (~5 time constants at
        // 0.8 s) it must sit within 2% of the target.
        assert!(
            (state.ratio - 0.25).abs() < 0.02,
            "ratio should settle near 0.25, got {}",
            state.ratio
        );
        // Sanity: the output pitch must be well below the 440 Hz input.
        let hz = crossings(&out, n - sr as usize, n, sr);
        assert!(hz < 300.0, "dive should pull the pitch well down, got {hz} crossings/s");
    }
}
