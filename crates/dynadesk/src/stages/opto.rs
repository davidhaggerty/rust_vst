//! Optical compressor stage (LA-2A school).
//!
//! A fixed-curve gain computer driven by a smoothed envelope: the "optical
//! cell" slews with the mode's attack/release (compress vs limit), and the
//! gain reduction follows a soft exponential curve scaled by the peak
//! reduction knob. Makeup restores level. The result is the smooth, musical
//! "squish" of a photo cell rather than a hard-knee VCA.

use nice_plug::prelude::Enum;
use pedal_shared::{db_to_gain, EnvFollowerMode, EnvelopeFollower};

pub const DEFAULT_PEAK: f32 = 0.5;

/// Response mode: compress (medium) vs limit (fast attack, slow release).
#[derive(Enum, Clone, Copy, PartialEq, Eq, Debug)]
pub enum OptoMode {
    #[id = "compress"]
    Compress,
    #[id = "limit"]
    Limit,
}

impl OptoMode {
    fn times(self) -> (f32, f32) {
        match self {
            OptoMode::Compress => (10.0, 500.0),
            OptoMode::Limit => (2.0, 2000.0),
        }
    }
}

/// Per-channel state.
#[derive(Clone)]
pub struct State {
    pub env: EnvelopeFollower,
    last_sr: f32,
    last_mode: OptoMode,
}

impl Default for State {
    fn default() -> Self {
        Self {
            env: EnvelopeFollower::new(10.0, 500.0, EnvFollowerMode::Peak, 44_100.0),
            last_sr: 0.0,
            last_mode: OptoMode::Compress,
        }
    }
}

/// Immutable per-sample parameters.
pub struct Params {
    /// Peak reduction 0..1.
    pub peak: f32,
    /// Mode.
    pub mode: OptoMode,
}

/// Process one sample, returning `(compressed, gr_db)`.
pub fn process(input: f32, state: &mut State, params: &Params, sample_rate: f32) -> (f32, f32) {
    let sr = sample_rate.max(1.0);

    if (sr - state.last_sr).abs() > 0.5 || state.last_mode != params.mode {
        // The follower is built with a 44.1 kHz placeholder, and `set_times`
        // recomputes the coefficients from whatever rate the follower already
        // holds — so the rate has to be handed over first.
        state.env.set_sample_rate(sr);
        let (a, r) = params.mode.times();
        state.env.set_times(a, r);
        state.last_sr = sr;
        state.last_mode = params.mode;
    }

    let env = state.env.process(input);

    // Fixed opto curve: gr grows softly with the envelope and the peak knob.
    let amount = params.peak.clamp(0.0, 1.0);
    let gr_db = (1.0 - (-env * 6.0 * amount).exp()) * 12.0;

    let gr = db_to_gain(-gr_db);
    (input * gr, gr_db)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(peak: f32, mode: OptoMode) -> Params {
        Params { peak, mode }
    }

    #[test]
    fn zero_reduction_is_passthrough() {
        let mut state = State::default();
        let input = 0.3;
        let (out, gr) = process(input, &mut state, &params(0.0, OptoMode::Compress), 44_100.0);
        assert!((out - input).abs() < 1e-5, "no reduction should pass through");
        assert!(gr.abs() < 1e-5, "and report 0 dB of reduction");
    }

    #[test]
    fn high_reduction_squashes_loud_input() {
        let sr = 44_100.0;
        let mut state = State::default();
        let peak_in = 0.8_f32;
        let n = sr as usize;
        let mut out = vec![0.0_f32; n];
        let mut max_gr = 0.0_f32;
        for (i, sample) in out.iter_mut().enumerate() {
            let input = peak_in * (std::f32::consts::TAU * 220.0 * i as f32 / sr).sin();
            let (o, gr) = process(input, &mut state, &params(1.0, OptoMode::Compress), sr);
            *sample = o;
            max_gr = max_gr.max(gr);
        }
        assert!(max_gr > 3.0, "full reduction should apply real GR, got {max_gr}");
        // Measure the settled tail (the attack transient passes untouched).
        let peak_out = out[n - n / 4..].iter().fold(0.0_f32, |a, &s| a.max(s.abs()));
        assert!(
            peak_out < peak_in * 0.6,
            "the settled output should be squashed: {peak_out} vs {peak_in}"
        );
    }

    #[test]
    fn limit_mode_attacks_faster() {
        // With a step input, the limit mode reaches most of its reduction
        // sooner than compress mode.
        let sr = 44_100.0;
        let reach_time = |mode: OptoMode| {
            let mut state = State::default();
            let mut t = 0;
            for i in 0..(sr as usize / 10) {
                let (_, gr) = process(0.7, &mut state, &params(1.0, mode), sr);
                if gr > 6.0 {
                    t = i;
                    break;
                }
            }
            t
        };
        let fast = reach_time(OptoMode::Limit);
        let slow = reach_time(OptoMode::Compress);
        assert!(fast < slow, "limit should reach GR sooner: {fast} vs {slow}");
    }

    /// An attack time is a wall-clock time, so ten milliseconds of envelope has
    /// to look the same at any sample rate. The follower is built with a
    /// 44.1 kHz placeholder that only `set_sample_rate` replaces.
    #[test]
    fn envelope_timing_follows_the_sample_rate() {
        fn envelope_after_ten_ms(sample_rate: f32) -> f32 {
            let mut state = State::default();
            let settings = params(1.0, OptoMode::Compress);
            for _ in 0..(sample_rate / 100.0) as usize {
                process(1.0, &mut state, &settings, sample_rate);
            }
            state.env.envelope
        }

        let reference = envelope_after_ten_ms(44_100.0);
        let fast = envelope_after_ten_ms(48_000.0);
        assert!(
            (reference - fast).abs() < 0.02,
            "10 ms of attack: {reference} at 44.1 kHz vs {fast} at 48 kHz"
        );
    }
}
