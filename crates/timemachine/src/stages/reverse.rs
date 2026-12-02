//! Reverse-echo stage.
//!
//! The input streams continuously into a short ring. The wet signal reads
//! the ring *backwards* with the same dual-voice sin-squared crossfade used
//! by the pitch shifter — a negative read ratio plays the record in reverse
//! at the same pitch, click-free. `span` picks how much history gets
//! reversed (the "reverse length"), and an octave-up mode doubles the read
//! speed for the soaring -2x reverse.

use pedal_shared::{rate_samples_pow2, read_ring, TUNING_RATE};

/// Ring capacity at [`TUNING_RATE`] (a fixed *duration* of history).
pub const BUFFER_SIZE: usize = 32768;

#[derive(Clone)]
pub struct State {
    pub buffer: Vec<f32>,
    pub write_idx: usize,
    /// Voice offsets (kept exactly half a period apart).
    pub d0: f32,
    pub d1: f32,
    /// Wet-path tone filter state.
    pub wet_filter: f32,
}

impl State {
    /// State for `sample_rate`. The ring holds a fixed duration of history, so
    /// at 96 kHz it needs twice the samples; without that a 700 ms reversed
    /// span silently becomes 350 ms.
    pub fn new(sample_rate: f32) -> Self {
        let buffer = vec![0.0; rate_samples_pow2(BUFFER_SIZE, sample_rate).max(2)];
        let period = (buffer.len() / 2) as f32;
        Self { buffer, write_idx: 0, d0: period * 0.25, d1: period * 0.75, wet_filter: 0.0 }
    }

    pub fn clear(&mut self) {
        self.buffer.fill(0.0);
        self.write_idx = 0;
        self.wet_filter = 0.0;
        let period = (self.buffer.len() / 2) as f32;
        self.d0 = period * 0.25;
        self.d1 = period * 0.75;
    }
}

impl Default for State {
    fn default() -> Self {
        Self::new(TUNING_RATE)
    }
}

/// Immutable per-sample parameters.
pub struct Params {
    /// Reversed history window, clamped to at most 400 ms.
    pub span_ms: f32,
    /// Octave-up reverse (read at -2x) when set.
    pub octave_up: bool,
    /// Wet tone 0..1.
    pub tone: f32,
}

/// Milliseconds of reversed history to samples.
pub fn span_to_samples(span_ms: f32, sample_rate: f32) -> f32 {
    span_ms.clamp(0.0, 400.0) * 0.001 * sample_rate.max(1.0)
}

#[inline]
fn window_gain(d: f32, span: f32) -> f32 {
    let phi = (d / span).clamp(0.0, 1.0);
    (std::f32::consts::PI * phi).sin().powi(2)
}

/// Process one sample, returning the reversed wet signal.
pub fn process(input: f32, state: &mut State, params: &Params, sample_rate: f32) -> f32 {
    let sr = sample_rate.max(1.0);

    // The read head travels *backward* across the most recent `span`
    // samples: read ratio = -1 (or -2 for octave-up) with the window period
    // equal to the span itself, so `x = w - d` stays inside the reversed
    // window and advances at exactly `ratio` per sample (negative =>
    // backward, pitch preserved; -2 => backward at double speed).
    let ratio = if params.octave_up { -2.0 } else { -1.0 };
    let period = (state.buffer.len() / 2) as f32;
    let span = span_to_samples(params.span_ms, sr).max(64.0).min(period);

    let mask = state.buffer.len() - 1;
    state.buffer[state.write_idx] = input;
    state.write_idx = (state.write_idx + 1) & mask;
    let w = state.write_idx as f32;

    // Keep the voice spacing exactly half a period (they share the same
    // wrap, so the windows still sum to 1).
    let step = 1.0 - ratio; // 2.0 or 3.0
    state.d0 += step;
    state.d1 += step;
    if state.d0 >= span {
        state.d0 -= span;
        state.d1 -= span;
    } else if state.d0 < 0.0 {
        state.d0 += span;
        state.d1 += span;
    }

    let out0 = read_ring(&state.buffer, w - state.d0) * window_gain(state.d0, span);
    let out1 = read_ring(&state.buffer, w - state.d1) * window_gain(state.d1, span);
    let wet = (out0 + out1) * 0.5;

    // Warm tone on the wet path.
    let cutoff = 400.0 + params.tone * 12_000.0;
    let alpha = (-2.0 * std::f32::consts::PI * cutoff / sr).exp();
    state.wet_filter = wet * (1.0 - alpha) + state.wet_filter * alpha;
    state.wet_filter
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
    fn reverse_preserves_pitch() {
        // Reading backward at -1x keeps 440 Hz (880 crossings/s).
        let sr = 44_100.0;
        let mut state = State::default();
        let n = (1.5 * sr) as usize;
        let mut out = vec![0.0_f32; n];
        for (i, sample) in out.iter_mut().enumerate() {
            let input = (std::f32::consts::TAU * 440.0 * i as f32 / sr).sin();
            *sample = process(
                input,
                &mut state,
                &Params { span_ms: 240.0, octave_up: false, tone: 1.0 },
                sr,
            );
        }
        let hz = crossings(&out, n / 3, n, sr);
        assert!(
            (hz - 880.0).abs() / 880.0 < 0.08,
            "reverse should keep 440 Hz (880 crossings/s), got {hz}"
        );
    }

    #[test]
    fn octave_up_reverse_doubles_pitch() {
        let sr = 44_100.0;
        let mut state = State::default();
        let n = (1.5 * sr) as usize;
        let mut out = vec![0.0_f32; n];
        for (i, sample) in out.iter_mut().enumerate() {
            let input = (std::f32::consts::TAU * 220.0 * i as f32 / sr).sin();
            *sample = process(
                input,
                &mut state,
                &Params { span_ms: 240.0, octave_up: true, tone: 1.0 },
                sr,
            );
        }
        let hz = crossings(&out, n / 3, n, sr);
        assert!(
            (hz - 880.0).abs() / 880.0 < 0.08,
            "-2x reverse should give 440 Hz (880 crossings/s), got {hz}"
        );
    }
}
