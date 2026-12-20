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
//! - Window period `P = N/2` at 48 kHz, scaled before rounding ring capacity.
//! - Per-sample: write input, then `d += (1 - ratio)` (in samples), wrap `d`
//!   into `[0, P)`, read at `x = w - d` with linear interpolation.

use pedal_shared::{rate_samples_pow2, TUNING_RATE};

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
    period: f32,
}

impl State {
    /// State for `sample_rate`. The ring holds a *duration*, and the window
    /// period scales independently of ring padding, keeping the same number of
    /// milliseconds instead of half of them (which is what made the shifted
    /// pitch and its first echo drift with the host rate).
    pub fn new(sample_rate: f32) -> Self {
        let len = rate_samples_pow2(BUFFER_SIZE, sample_rate);
        let period = super::window_samples(BUFFER_SIZE, sample_rate);
        Self { buffer: vec![0.0; len], write_idx: 0, period, d0: period * 0.25 }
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
    let period = state.period;

    // Write first so a zero-delay read (d -> 0) sees the current sample.
    state.buffer[state.write_idx] = input;
    state.write_idx = (state.write_idx + 1) & mask;

    let w = state.write_idx as f32 - 1.0;
    super::shift_sample(input, &state.buffer, w, &mut state.d0, period, ratio)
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
    fn window_duration_ignores_ring_padding() {
        for sr in [44100.0, 48000.0, 88200.0, 96000.0] {
            let state = State::new(sr);
            assert!((state.period / sr - 4096.0 / 48000.0).abs() < 1e-6);
            assert!(state.period <= state.buffer.len() as f32);
        }
    }

    #[test]
    fn unity_ratio_preserves_frequency() {
        let sr = 44_100.0;
        let mut state = State::default();
        let n = 2 * sr as usize;
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            let input = (std::f32::consts::TAU * 220.0 * i as f32 / sr).sin();
            let y = process(input, &mut state, 1.0);
            assert_eq!(y, input);
            out.push(y);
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
            let sum = pedal_shared::window_gain(d0, period)
                + pedal_shared::window_gain(d1 % period, period);
            assert!((sum - 1.0).abs() < 1e-4, "window sum at d0={d0} is {sum}, want 1");
        }
    }
}
