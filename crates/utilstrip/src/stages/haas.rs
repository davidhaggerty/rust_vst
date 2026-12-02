//! Mono-to-stereo widener stage (Haas trick).
//!
//! The mono sum goes to the left unchanged while the right gets a short,
//! toned copy delayed by up to ~18 ms — the Haas precedence effect makes a
//! mono source sound wide without comb filtering or phase tricks. `width`
//! sets the delay amount; `center` blends the dry mono back in.

use pedal_shared::{lerp, one_pole_lp, rate_samples_pow2, read_ring, TUNING_RATE};

pub const BUFFER_SIZE: usize = 4096; // power of two

pub const DEFAULT_WIDTH: f32 = 0.5;

/// Per-channel state (one shared Haas line).
#[derive(Clone)]
pub struct State {
    pub buffer: Vec<f32>,
    pub write_idx: usize,
    pub tone_state: f32,
}

impl State {
    /// State for `sample_rate`. The line is a *duration* (up to 18 ms), so the
    /// ring has to grow with the rate or the widest settings wrap around and
    /// land on the wrong sample.
    pub fn new(sample_rate: f32) -> Self {
        Self {
            buffer: vec![0.0; rate_samples_pow2(BUFFER_SIZE, sample_rate)],
            write_idx: 0,
            tone_state: 0.0,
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
    /// Width 0..1 -> Haas delay 0..18 ms.
    pub width: f32,
    /// Center blend 0..1 (mono in both channels).
    pub center: f32,
}

/// Map width (0..1) to the Haas delay in ms.
pub fn width_to_delay_ms(width: f32) -> f32 {
    width.clamp(0.0, 1.0) * 18.0
}

/// Process one mono sample, returning `(left, right)`.
pub fn process(mono: f32, state: &mut State, params: &Params, sample_rate: f32) -> (f32, f32) {
    let sr = sample_rate.max(1.0);

    let delay_ms = width_to_delay_ms(params.width);
    let delay = delay_ms * sr / 1000.0;

    // Write, then read from the just-written position so a zero-delay read
    // (width 0) sees the current sample and the channels stay identical.
    state.buffer[state.write_idx] = mono;
    let read_pos = state.write_idx as f32 - delay;
    let right_raw = read_ring(&state.buffer, read_pos);
    state.write_idx = (state.write_idx + 1) & (state.buffer.len() - 1);

    let center = params.center.clamp(0.0, 1.0);
    // Only the *delayed* copy is toned; at width 0 there is no copy and the
    // channels are identical.
    let right = if delay < 0.5 {
        mono
    } else {
        state.tone_state = one_pole_lp(right_raw, state.tone_state, 6000.0, sr);
        lerp(mono, state.tone_state, 1.0 - center * 0.5)
    };
    (mono, right)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(width: f32, center: f32) -> Params {
        Params { width, center }
    }

    #[test]
    fn width_creates_a_delayed_right_copy() {
        // An impulse on the mono input appears on the right at ~width ms.
        let sr = 44_100.0;
        let mut state = State::default();
        let delay = (9.0 * sr / 1000.0) as usize; // width 0.5 -> 9 ms
        let n = delay + 500;
        let mut right_peak_at = 0;
        let mut right_peak = 0.0_f32;
        for i in 0..n {
            let mono = if i == 0 { 1.0 } else { 0.0 };
            let (_, r) = process(mono, &mut state, &params(0.5, 0.0), sr);
            if r.abs() > right_peak {
                right_peak = r.abs();
                right_peak_at = i;
            }
        }
        assert!(
            ((right_peak_at as isize - delay as isize).abs() as f32 / delay as f32) < 0.1,
            "right copy should arrive at ~{delay}, got {right_peak_at}"
        );
        assert!(right_peak > 0.3, "the right copy should be audible");
    }

    #[test]
    fn ring_holds_the_widest_delay_at_any_rate() {
        // 18 ms is the widest setting. The ring has to be at least that long
        // at every rate, and twice as long at twice the rate, or the widest
        // widths wrap around and read the wrong sample.
        for &sr in &[44_100.0_f32, 48_000.0, 96_000.0, 192_000.0] {
            let state = State::new(sr);
            let widest = width_to_delay_ms(1.0) * sr / 1000.0;
            assert!(
                (state.buffer.len() as f32) > widest,
                "ring of {} samples cannot hold the {widest}-sample 18 ms delay at {sr} Hz",
                state.buffer.len()
            );
        }
        assert_eq!(
            State::new(96_000.0).buffer.len(),
            2 * State::new(48_000.0).buffer.len(),
            "the ring is a duration, so it doubles with the rate"
        );
    }

    #[test]
    fn zero_width_is_mono() {
        let mut state = State::default();
        let (l, r) = process(0.4, &mut state, &params(0.0, 0.0), 44_100.0);
        assert!((l - r).abs() < 1e-5, "zero width should be identical channels");
    }
}
