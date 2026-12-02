//! Buffer stutter stage.
//!
//! While engaged, the most recent `len` samples of input are captured and
//! replayed in a loop (the read head runs at `speed`, so the stutter can
//! skip or repeat), blended over the dry signal — the broken-sampler
//! "stutter" used for glitchy fills. While off, the signal passes through.

use pedal_shared::{rate_samples_pow2, read_ring, TUNING_RATE};

pub const BUFFER_SIZE: usize = 8192; // power of two at the tuning rate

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
        }
    }

    pub fn clear(&mut self) {
        self.buffer.fill(0.0);
        self.write_idx = 0;
        self.read_pos = 0.0;
        self.anchor = None;
        self.fresh = 0;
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

    // Always record (so the segment is fresh when engaged).
    state.buffer[state.write_idx] = input;
    state.write_idx = (state.write_idx + 1) & (state.buffer.len() - 1);
    state.fresh = state.fresh.saturating_add(1);

    if !params.on {
        state.anchor = None;
        state.fresh = 0;
        return input;
    }

    let len = (params.len_ms * sr / 1000.0).max(16.0).min((state.buffer.len() / 2).max(1) as f32)
        as usize;

    // Capture the loop once `len` fresh samples exist — the read head then
    // loops this *frozen* segment at `speed`, so `speed` is the true playback
    // rate (1.0 = pitch-preserving repeat) instead of the old `1 + speed`
    // runaway from the sliding anchor.
    let anchor = match state.anchor {
        Some(anchor) if state.fresh >= len => anchor,
        _ => {
            state.anchor =
                Some((state.write_idx + state.buffer.len() - len) & (state.buffer.len() - 1));
            state.read_pos = 0.0;
            state.anchor.unwrap()
        }
    };

    let sample = read_ring(&state.buffer, anchor as f32 + state.read_pos);

    state.read_pos += params.speed.clamp(0.25, 2.0);
    if state.read_pos >= len as f32 {
        state.read_pos -= len as f32;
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
