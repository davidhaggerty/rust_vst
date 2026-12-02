//! Lo-fi glitch delay stage.
//!
//! A classic feedback delay whose repeats are degraded as they travel: the
//! fed-back echo passes through a bitcrusher (`bits`), a warm LP (`tone`)
//! and a soft saturation (`drive`), so each repeat gets dustier — the
//! "cassette that decays" sound. The line is a power-of-two ring read with
//! interpolation.

use pedal_shared::{fast_tanh, lerp, one_pole_lp, quantize, rate_samples_pow2, read_ring};

pub const BUFFER_SIZE: usize = 131_072; // power of two, ~3 s at 44.1 kHz

pub const DEFAULT_BITS: f32 = 9.0;
pub const DEFAULT_DRIVE: f32 = 0.15;

/// Per-channel state.
#[derive(Clone)]
pub struct State {
    pub buffer: Vec<f32>,
    pub write_idx: usize,
    pub tone_state: f32,
    /// Feedback tap from the previous sample.
    pub fb_tap: f32,
}

impl State {
    /// State for `sample_rate`; the line is allocated in *time* so the delay
    /// range does not shrink at higher rates.
    pub fn new(sample_rate: f32) -> Self {
        Self {
            buffer: vec![0.0; rate_samples_pow2(BUFFER_SIZE, sample_rate)],
            write_idx: 0,
            tone_state: 0.0,
            fb_tap: 0.0,
        }
    }

    pub fn clear(&mut self) {
        self.buffer.fill(0.0);
        self.write_idx = 0;
        self.tone_state = 0.0;
        self.fb_tap = 0.0;
    }
}

impl Default for State {
    fn default() -> Self {
        Self::new(pedal_shared::TUNING_RATE)
    }
}

/// Immutable per-sample parameters.
pub struct Params {
    /// Delay time in ms.
    pub time_ms: f32,
    /// Feedback 0..0.9.
    pub feedback: f32,
    /// Bit depth of the repeats 1..16.
    pub bits: f32,
    /// Tone 0..1.
    pub tone: f32,
    /// Repeat drive 0..1.
    pub drive: f32,
}

/// Process one sample.
pub fn process(input: f32, state: &mut State, params: &Params, sample_rate: f32) -> f32 {
    let sr = sample_rate.max(1.0);
    let delay =
        (params.time_ms * sr / 1000.0).clamp(1.0, (state.buffer.len() as f32 * 0.5).max(1.0));

    let read_pos = state.write_idx as f32 - delay;
    let wet = read_ring(&state.buffer, read_pos);

    // Degrade the feedback tap: quantize, tone, saturate.
    let fb_sig = state.fb_tap;
    let crushed = quantize(fb_sig, params.bits);
    let cutoff = 300.0 + params.tone * 9_000.0;
    let toned = one_pole_lp(crushed, state.tone_state, cutoff, sr);
    state.tone_state = toned;
    let driven = if params.drive > 0.001 {
        let g = 1.0 + params.drive * 2.5;
        lerp(toned, fast_tanh(toned * g), params.drive)
    } else {
        toned
    };

    state.buffer[state.write_idx] = input + driven * params.feedback.clamp(0.0, 0.9);
    state.write_idx = (state.write_idx + 1) & (state.buffer.len() - 1);
    state.fb_tap = wet;

    wet
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(time: f32, fb: f32, bits: f32, tone: f32, drive: f32) -> Params {
        Params { time_ms: time, feedback: fb, bits, tone, drive }
    }

    #[test]
    fn impulse_returns_at_delay_time() {
        let sr = 44_100.0;
        let mut state = State::default();
        let time = (380.0 * sr / 1000.0) as usize;
        let n = time + 1000;
        let mut peak_at = 0;
        let mut peak = 0.0_f32;
        for i in 0..n {
            let input = if i == 0 { 1.0 } else { 0.0 };
            let out = process(input, &mut state, &params(380.0, 0.5, 16.0, 1.0, 0.0), sr);
            if out.abs() > peak {
                peak = out.abs();
                peak_at = i;
            }
        }
        assert!(
            ((peak_at as isize - time as isize).abs() as f32 / time as f32) < 0.05,
            "echo should arrive at ~{time}, got {peak_at}"
        );
        assert!(peak > 0.3, "the echo should be audible, peak {peak}");
    }

    #[test]
    fn low_bits_quantize_the_repeats() {
        // 2-bit repeats can only take a few distinct levels: a constant input
        // produces a small set of distinct echo values (vs 16-bit which is
        // effectively continuous). Compare the distinct count over a window.
        let sr = 44_100.0;
        let distinct = |bits: f32| {
            let mut state = State::default();
            let mut values = std::collections::HashSet::new();
            let n = (0.2 * sr) as usize;
            for i in 0..n {
                let input = if i == 0 { 1.0 } else { 0.0 };
                let out = process(input, &mut state, &params(40.0, 0.8, bits, 1.0, 0.0), sr);
                if out.abs() > 0.01 {
                    values.insert((out * 1000.0).round() as i32);
                }
            }
            values.len()
        };
        let coarse = distinct(2.0);
        let fine = distinct(16.0);
        assert!(coarse < fine, "2-bit repeats should be coarser: {coarse} vs {fine}");
    }
}
