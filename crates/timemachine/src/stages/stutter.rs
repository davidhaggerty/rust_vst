//! Buffer stutter stage.
//!
//! While engaged, the most recent `len` samples of input are captured and
//! replayed in a loop (the read head runs at `speed`, so the stutter can
//! skip or repeat), blended over the dry signal — the broken-sampler
//! "stutter" used for glitchy fills. While off, the signal passes through.

use pedal_shared::{lerp, rate_samples_pow2, TUNING_RATE};

pub const BUFFER_SIZE: usize = 28_800; // three 200 ms segments at 48 kHz

pub const DEFAULT_SPEED: f32 = 1.0;

/// Per-channel state.
#[derive(Clone)]
pub struct State {
    pub buffer: Vec<f32>,
    pub write_idx: usize,
    /// Read position within the looped segment (samples).
    pub read_pos: f32,
    /// Frozen loop anchor (ring index) once the capture has landed, or `None`
    /// while still recording toward it.
    pub anchor: Option<usize>,
    /// Samples recorded since the last clear — the capture waits for `len` of
    /// them so it never loops a ring full of zeros right after a clear.
    pub fresh: usize,
    captured_len: usize,
}

impl State {
    /// State for `sample_rate`; the captured segment is a duration, so the
    /// ring grows with the rate.
    pub fn new(sample_rate: f32) -> Self {
        Self {
            buffer: vec![0.0; rate_samples_pow2(BUFFER_SIZE, sample_rate)],
            write_idx: 0,
            read_pos: 0.0,
            anchor: None,
            fresh: 0,
            captured_len: 0,
        }
    }

    pub fn clear(&mut self) {
        self.buffer.fill(0.0);
        self.write_idx = 0;
        self.read_pos = 0.0;
        self.anchor = None;
        self.fresh = 0;
        self.captured_len = 0;
    }
}

impl Default for State {
    fn default() -> Self {
        Self::new(TUNING_RATE)
    }
}

/// Immutable per-sample parameters.
pub struct Params {
    /// Stutter engaged?
    pub on: bool,
    /// Segment length in ms.
    pub len_ms: f32,
    /// Read speed (0.25x..2x).
    pub speed: f32,
    /// Dry/wet blend 0..1.
    pub mix: f32,
}

/// Process one sample.
pub fn process(input: f32, state: &mut State, params: &Params, sample_rate: f32) -> f32 {
    let sr = sample_rate.max(1.0);

    if !params.on {
        state.anchor = None;
        state.fresh = 0;
        return input;
    }
    // Play each captured segment twice at unity speed. Swap only
    // at segment boundaries; never let a write wrap into the playing loop.
    let mask = state.buffer.len() - 1;
    let len = (params.len_ms.clamp(5.0, 200.0) * sr / 1000.0).round() as usize;
    let len = len.max(1).min((state.buffer.len() / 3).max(1));
    let sample = if let Some(anchor) = state.anchor {
        let i = state.read_pos as usize;
        let next = (i + 1) % state.captured_len;
        let y = lerp(
            state.buffer[(anchor + i) & mask],
            state.buffer[(anchor + next) & mask],
            state.read_pos.fract(),
        );
        state.read_pos =
            (state.read_pos + params.speed.clamp(0.25, 2.0)) % state.captured_len as f32;
        y
    } else {
        input
    };
    state.buffer[state.write_idx] = input;
    state.write_idx = (state.write_idx + 1) & mask;
    state.fresh += 1;
    let capture_after = if state.anchor.is_some() { 2 * len } else { len };
    if state.fresh >= capture_after {
        state.anchor = Some(state.write_idx.wrapping_sub(len) & mask);
        state.captured_len = len;
        state.read_pos = 0.0;
        state.fresh = 0;
    }

    let mix = params.mix.clamp(0.0, 1.0);
    input * (1.0 - mix) + sample * mix
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(on: bool, len: f32, speed: f32) -> Params {
        Params { on, len_ms: len, speed, mix: 1.0 }
    }

    #[test]
    fn full_length_repeats_at_every_rate() {
        for sr in [44100, 48000, 96000] {
            let mut state = State::new(sr as f32);
            for i in 0..sr {
                let y = process(
                    if i == 0 { 1.0 } else { 0.0 },
                    &mut state,
                    &params(true, 200.0, 1.0),
                    sr as f32,
                );
                assert_eq!(y, if i == 0 || i == sr / 5 || i == 2 * sr / 5 { 1.0 } else { 0.0 });
            }
        }
    }

    #[test]
    fn off_is_passthrough() {
        let mut state = State::default();
        let input = 0.3;
        let out = process(input, &mut state, &params(false, 50.0, 1.0), 44_100.0);
        assert!((out - input).abs() < 1e-6, "off passes through");
    }

    #[test]
    fn stutter_repeats_the_segment() {
        // A constant 440 Hz sine keeps the live segment alive; the looped
        // read cycles with a period of exactly `len` samples (2205 = 22
        // periods of 440 Hz), so the output repeats exactly.
        let sr = 44_100.0;
        let mut state = State::default();
        let len = (50.0 * sr / 1000.0) as usize;
        let n = len * 4;
        let mut out = vec![0.0_f32; n];
        for (i, sample) in out.iter_mut().enumerate() {
            let input = 0.5 * (std::f32::consts::TAU * 440.0 * i as f32 / sr).sin();
            *sample = process(input, &mut state, &params(true, 50.0, 1.0), sr);
        }
        // Compare the middle cycle with the previous one (exact repeat).
        let mut diff = 0.0_f32;
        for i in len * 2..len * 3 {
            diff += (out[i] - out[i - len]).abs();
        }
        let avg_diff = diff / len as f32;
        assert!(avg_diff < 1e-4, "the stutter should repeat the segment (avg diff {avg_diff})");
    }
}
