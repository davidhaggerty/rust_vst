//! Dual-voice crossfaded pitch shifter stage.
//!
//! Pitch shifting via delay-line modulation: the recorded signal in a ring
//! buffer is read at `ratio` times write speed, which plays the content back
//! pitch-shifted by `ratio` (reading faster => up, slower => down).
//!
//! A single moving read pointer would click every time it catches up with the
//! write head, so two voices read simultaneously, half a window *apart in
//! time*. Each voice's gain is a raised-cosine (`sin²`) "velvet" window:
//!
//! ```text
//! g(φ) + g(φ + 0.5) = 1   (constant total gain -> no tremolo AM)
//! ```
//!
//! Both windows are exactly zero at their own wrap points, so the segment
//! jumps are inaudibly crossfaded. Layout:
//!
//! - Ring buffer `N` (power of two, ~186 ms at 44.1 kHz).
//! - Window period `P = N/2`.
//! - Per-sample: write input, then `d += (1 - ratio)` (in samples), wrap `d`
//!   into `[0, P)`, read at `x = w - d` with linear interpolation.

use pedal_shared::{rate_samples_pow2, read_ring, TUNING_RATE};

/// Ring buffer size (power of two — required by `read_ring`).
pub const BUFFER_SIZE: usize = 8192;

pub const DEFAULT_SHIFT_ST: f32 = 0.0;
pub const DEFAULT_CENTS: f32 = 0.0;
pub const DEFAULT_WIDTH: f32 = 0.5;

/// Per-channel pitch-shifter state.
#[derive(Clone)]
pub struct State {
    /// Ring buffer (allocated once; never on the audio thread).
    pub buffer: Vec<f32>,
    /// Write index.
    pub write_idx: usize,
    /// Voice offsets (samples, in `[0, PERIOD)`). Kept exactly `PERIOD/2`
    /// apart so the windows always sum to 1.
    pub d0: f32,
    pub d1: f32,
}

impl State {
    /// State for `sample_rate`. The ring holds a *duration*, and the window
    /// period is half of it, so at 96 kHz the window is the same number of
    /// milliseconds instead of half of them (which is what made the shifted
    /// pitch and its first echo drift with the host rate).
    pub fn new(sample_rate: f32) -> Self {
        let len = rate_samples_pow2(BUFFER_SIZE, sample_rate);
        let period = len as f32 * 0.5;
        Self { buffer: vec![0.0; len], write_idx: 0, d0: period * 0.25, d1: period * 0.75 }
    }
}

impl Default for State {
    fn default() -> Self {
        Self::new(TUNING_RATE)
    }
}

/// Convert semitones + cents to a linear `ratio` (same for left/right unless
/// the caller adds a width-based detune itself).
#[inline]
pub fn ratio_from_st(shift_st: f32, cents: f32) -> f32 {
    2.0_f32.powf((shift_st * 100.0 + cents) / 1200.0)
}

/// Process one sample. `ratio` is the target pitch ratio of this channel
/// (1.0 = unity; > 1 shifts up, < 1 shifts down).
pub fn process(input: f32, state: &mut State, ratio: f32) -> f32 {
    let mask = state.buffer.len() - 1;
    let period = state.buffer.len() as f32 * 0.5;

    // Write first so a zero-delay read (d -> 0) sees the current sample.
    state.buffer[state.write_idx] = input;
    state.write_idx = (state.write_idx + 1) & mask;

    let w = state.write_idx as f32;

    // Advance both voice offsets; they share the same rate so their relative
    // spacing (and the window-sum invariant) is preserved exactly.
    let step = 1.0 - ratio;
    state.d0 += step;
    state.d1 += step;

    wrap_state(state, period);

    let out0 = read_ring(&state.buffer, w - state.d0) * window_gain(state.d0, period);
    let out1 = read_ring(&state.buffer, w - state.d1) * window_gain(state.d1, period);

    (out0 + out1) * 0.5
}

/// Wrap both voice offsets back into `[0, PERIOD)` after advancing, where
/// `PERIOD` is half the live ring, not a sample count tuned at 48 kHz.
fn wrap_state(state: &mut State, period: f32) {
    if state.d0 >= period {
        state.d0 -= period;
        state.d1 -= period;
    } else if state.d0 < 0.0 {
        state.d0 += period;
        state.d1 += period;
    }
    debug_assert!((state.d0 - state.d1).abs() - period * 0.5 < 0.001);
}

/// Raised-cosine window: 0 at the wrap points, 1 at the center.
#[inline]
fn window_gain(d: f32, period: f32) -> f32 {
    let phi = (d / period).clamp(0.0, 1.0);
    (std::f32::consts::PI * phi).sin().powi(2)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Zero crossings of a mono signal over [from, to) samples.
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

    fn run(ratio: f32, seconds: usize, keep: usize) -> Vec<f32> {
        let sr = 44_100.0;
        let mut state = State::default();
        let n = seconds * sr as usize;
        let mut out = vec![0.0_f32; n];
        for (i, sample) in out.iter_mut().enumerate() {
            // 440 Hz sine, 0.3 amplitude.
            let input = 0.3 * (std::f32::consts::TAU * 440.0 * i as f32 / sr).sin();
            *sample = process(input, &mut state, ratio);
        }
        out.truncate(keep);
        out
    }

    #[test]
    fn unity_ratio_preserves_frequency() {
        // ratio = 1 => the offsets never move and both voices read static
        // positions, so the output is a fixed sum of two 220 Hz copies —
        // same pitch, constant amplitude (no AM), just phase-shifted.
        let sr = 44_100.0;
        let mut state = State::default();
        let n = 2 * sr as usize;
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            let input = (std::f32::consts::TAU * 220.0 * i as f32 / sr).sin();
            out.push(process(input, &mut state, 1.0));
        }
        let crossing_hz = crossings(&out, n / 4, n, sr);
        assert!(
            (crossing_hz - 440.0).abs() / 440.0 < 0.04,
            "unity ratio should keep 220 Hz (440 crossings/s), measured {crossing_hz}"
        );
    }

    #[test]
    fn plus_twelve_semitones_doubles_frequency() {
        // +12 st => ratio 2. A 440 Hz input must come out at ~880 Hz.
        let keep = (0.8 * 44_100.0) as usize;
        let out = run(2.0, 2, keep);
        let from = keep / 4; // skip the transient/ring warmup
                             // A sine at f Hz crosses zero 2f times per second.
        let crossing_hz = crossings(&out, from, out.len(), 44_100.0);
        assert!(
            (crossing_hz - 1760.0).abs() / 1760.0 < 0.04,
            "expected ~880 Hz (1760 crossings/s), measured {crossing_hz}"
        );
    }

    #[test]
    fn minus_twelve_semitones_halves_frequency() {
        // -12 st => ratio 0.5. A 440 Hz input must come out at ~220 Hz.
        let keep = (0.8 * 44_100.0) as usize;
        let out = run(0.5, 2, keep);
        let from = keep / 4;
        let crossing_hz = crossings(&out, from, out.len(), 44_100.0);
        assert!(
            (crossing_hz - 440.0).abs() / 440.0 < 0.04,
            "expected ~220 Hz (440 crossings/s), measured {crossing_hz}"
        );
    }

    #[test]
    fn window_sum_is_constant() {
        // g(phi) + g(phi + 0.5) == 1 for every phase.
        let period = State::default().buffer.len() as f32 * 0.5;
        for i in 0..=4096 {
            let d0 = i as f32;
            let d1 = d0 + period * 0.5;
            let sum = window_gain(d0, period) + window_gain(d1 % period, period);
            assert!((sum - 1.0).abs() < 1e-4, "window sum at d0={d0} is {sum}, want 1");
        }
    }
}
