//! Shimmer echo stage.
//!
//! A feedback delay whose repeats are *raised an octave*: each trip around
//! the loop the echo is resampled through a dual-voice pitch shifter (the
//! same sin² crossfade the reverse stage and PitchWitch use) and toned, then
//! fed back — the classic soaring "shimmer" repeat that climbs like a choir.
//! `shimmer` blends the octave path against the clean feedback.

use pedal_shared::{lerp, one_pole_lp, rate_samples_pow2, read_ring, window_gain};

pub const BUFFER_SIZE: usize = 131_072; // power of two, ~3 s at 44.1 kHz

/// Octave-up resampler ring (feedback path) — a duration, like every ring
/// here, so the crossfade window is the same length at any host rate.
pub const SHIMMER_BUFFER: usize = 4_096;

pub const DEFAULT_SHIMMER: f32 = 0.5;
pub const DEFAULT_MIX: f32 = 0.4;
pub const DEFAULT_TONE: f32 = 0.5;

/// Per-channel state.
#[derive(Clone)]
pub struct State {
    pub buffer: Vec<f32>,
    pub write_idx: usize,
    /// Octave-up resampler ring (the shimmer path).
    pub shim_buffer: Vec<f32>,
    pub shim_write_idx: usize,
    /// Voice offsets (samples, in `[0, PERIOD)`). Kept exactly `PERIOD/2`
    /// apart so the windows always sum to 1.
    pub d0: f32,
    pub d1: f32,
    pub lp_state: f32,
    pub fb_tap: f32,
}

impl State {
    /// State for `sample_rate`; the halo's looping delay is a duration, so the
    /// ring grows with the rate.
    pub fn new(sample_rate: f32) -> Self {
        let shim_buffer = vec![0.0; rate_samples_pow2(SHIMMER_BUFFER, sample_rate)];
        let period = shim_buffer.len() as f32 * 0.5;
        Self {
            buffer: vec![0.0; rate_samples_pow2(BUFFER_SIZE, sample_rate)],
            write_idx: 0,
            shim_buffer,
            shim_write_idx: 0,
            d0: period * 0.25,
            d1: period * 0.75,
            lp_state: 0.0,
            fb_tap: 0.0,
        }
    }

    pub fn clear(&mut self) {
        self.buffer.fill(0.0);
        self.write_idx = 0;
        self.shim_buffer.fill(0.0);
        self.shim_write_idx = 0;
        let period = self.shim_buffer.len() as f32 * 0.5;
        self.d0 = period * 0.25;
        self.d1 = period * 0.75;
        self.lp_state = 0.0;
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
    /// Shimmer blend 0..1 (octave-up in the feedback path).
    pub shimmer: f32,
    /// Tone 0..1 on the feedback path.
    pub tone: f32,
}

/// Octave-up resampler: two read voices half a window apart sweep through the
/// ring at ratio 2.0, crossfaded by sin² windows that always sum to 1 — the
/// same trick as the reverse stage and PitchWitch's shifter.
fn octave_up(input: f32, state: &mut State) -> f32 {
    let mask = state.shim_buffer.len() - 1;
    let period = state.shim_buffer.len() as f32 * 0.5;

    // Write first so a zero-delay read sees the current sample.
    state.shim_buffer[state.shim_write_idx] = input;
    state.shim_write_idx = (state.shim_write_idx + 1) & mask;

    let w = state.shim_write_idx as f32;
    // ratio 2.0 => step = -1.0: the voices chase the write head one sample
    // per sample, so the material between them plays at double speed.
    state.d0 -= 1.0;
    state.d1 -= 1.0;
    if state.d0 >= period {
        state.d0 -= period;
        state.d1 -= period;
    } else if state.d0 < 0.0 {
        state.d0 += period;
        state.d1 += period;
    }

    let out0 = read_ring(&state.shim_buffer, w - state.d0) * window_gain(state.d0, period);
    let out1 = read_ring(&state.shim_buffer, w - state.d1) * window_gain(state.d1, period);
    out0 + out1
}

/// Process one sample.
pub fn process(input: f32, state: &mut State, params: &Params, sample_rate: f32) -> f32 {
    let sr = sample_rate.max(1.0);
    let delay =
        (params.time_ms * sr / 1000.0).clamp(1.0, (state.buffer.len() as f32 * 0.5).max(1.0));

    let read_pos = state.write_idx as f32 - delay;
    let wet = read_ring(&state.buffer, read_pos);

    // Feedback path: clean echo + shimmered (octave-up) echo. The octave comes
    // from a real resampling pitch shift — the same dual-voice sin² crossfade
    // as the reverse stage — not a rectifier, which only "doubles" a sine and
    // turns real material into harmonic mush.
    let fb_sig = state.fb_tap;
    let octave_up = octave_up(fb_sig, state);
    let shimmer = params.shimmer.clamp(0.0, 1.0);
    let mixed = lerp(fb_sig, octave_up, shimmer);

    // Tone the feedback.
    let cutoff = 400.0 + params.tone * 7_000.0;
    state.lp_state = one_pole_lp(mixed, state.lp_state, cutoff, sr);
    let fb_in = state.lp_state;

    state.buffer[state.write_idx] = input + fb_in * params.feedback.clamp(0.0, 0.9);
    state.write_idx = (state.write_idx + 1) & (state.buffer.len() - 1);
    state.fb_tap = wet;

    wet
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(time: f32, fb: f32, shimmer: f32, tone: f32) -> Params {
        Params { time_ms: time, feedback: fb, shimmer, tone }
    }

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
    fn impulse_returns_at_delay_time() {
        let sr = 44_100.0;
        let mut state = State::default();
        let time = (420.0 * sr / 1000.0) as usize;
        let n = time + 1000;
        let mut peak_at = 0;
        let mut peak = 0.0_f32;
        for i in 0..n {
            let input = if i == 0 { 1.0 } else { 0.0 };
            let out = process(input, &mut state, &params(420.0, 0.5, 0.0, 1.0), sr);
            if out.abs() > peak {
                peak = out.abs();
                peak_at = i;
            }
        }
        assert!(
            ((peak_at as isize - time as isize).abs() as f32 / time as f32) < 0.05,
            "echo at ~{time}, got {peak_at}"
        );
    }

    #[test]
    fn shimmer_raises_the_repeat_pitch() {
        // A 440 Hz burst into the loop: with shimmer the *second* echo region
        // crosses more often (rectified -> ~880 Hz) than with shimmer 0.
        let sr = 44_100.0;
        let run = |shimmer: f32| {
            let mut state = State::default();
            let time = (100.0 * sr / 1000.0) as usize; // 4410
            let n = time * 4;
            let mut out = vec![0.0_f32; n];
            for (i, sample) in out.iter_mut().enumerate() {
                let burst = if i < 400 {
                    0.4 * (std::f32::consts::TAU * 440.0 * i as f32 / sr).sin()
                } else {
                    0.0
                };
                *sample = process(burst, &mut state, &params(100.0, 0.8, shimmer, 1.0), sr);
            }
            // Count crossings in the second echo region (2..3 delay times).
            crossings(&out, time * 2 + 100, time * 3 - 100, sr)
        };
        let plain = run(0.0);
        let shimmered = run(1.0);
        assert!(
            shimmered > plain * 1.2,
            "shimmer should raise the repeat pitch: {plain} vs {shimmered}"
        );
    }
}
