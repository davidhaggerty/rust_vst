//! Swelling reverb stage.
//!
//! A comb/allpass reverb tank whose wet gain *rises slowly* after the input
//! begins (a slow-attack envelope on the wet path), then holds — the
//! ambient pad swell. The dry stays immediate so notes are still audible;
//! the tail blooms in behind them.

use pedal_shared::{rate_samples, EnvelopeFollower, TUNING_RATE};

pub const NUM_COMBS: usize = 5;
pub const NUM_ALLPASS: usize = 2;

const COMB_TUNING: [usize; NUM_COMBS] = [789, 951, 1103, 1277, 1451];
const ALLPASS_TUNING: [usize; NUM_ALLPASS] = [197, 311];

pub const DEFAULT_SWELL: f32 = 0.6;

#[derive(Clone)]
pub(crate) struct Comb {
    buf: Vec<f32>,
    idx: usize,
    damp: f32,
}

impl Comb {
    fn new(len: usize) -> Self {
        Self { buf: vec![0.0; len], idx: 0, damp: 0.0 }
    }
}

#[derive(Clone)]
pub(crate) struct Allpass {
    buf: Vec<f32>,
    idx: usize,
}

impl Allpass {
    fn new(len: usize) -> Self {
        Self { buf: vec![0.0; len], idx: 0 }
    }
}

/// Per-channel state.
#[derive(Clone)]
pub struct State {
    pub combs: Vec<Comb>,
    pub allpasses: Vec<Allpass>,
    pub env: EnvelopeFollower,
    /// Current wet swell gain.
    pub wet_gain: f32,
    last_sr: f32,
}

impl State {
    /// Swell-tank state for `sample_rate`; the comb tunings are times, so they
    /// are rebuilt per rate.
    pub fn new(sample_rate: f32) -> Self {
        let sr = sample_rate.max(1.0);
        Self {
            combs: COMB_TUNING.iter().map(|&t| Comb::new(rate_samples(t, sr))).collect(),
            allpasses: ALLPASS_TUNING.iter().map(|&t| Allpass::new(rate_samples(t, sr))).collect(),
            env: EnvelopeFollower::new(50.0, 2000.0, pedal_shared::EnvFollowerMode::Peak, sr),
            wet_gain: 0.0,
            last_sr: sr,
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
    /// Comb feedback 0..0.95.
    pub decay: f32,
    /// Swell attack 0..1 -> 0.1..5 s.
    pub swell: f32,
}

/// Map swell (0..1) to seconds.
pub fn swell_to_sec(swell: f32) -> f32 {
    swell.clamp(0.0, 1.0) * 4.9 + 0.1
}

/// Process one sample.
pub fn process(input: f32, state: &mut State, params: &Params, sample_rate: f32) -> f32 {
    let sr = sample_rate.max(1.0);

    if (sr - state.last_sr).abs() > 0.5 {
        state.env.set_sample_rate(sr);
        state.last_sr = sr;
    }
    let attack_ms = swell_to_sec(params.swell) * 1000.0;
    state.env.set_times(attack_ms, 2000.0);

    let fb = params.decay.clamp(0.0, 0.95);
    let damp = 0.3;

    // Reverb tank.
    let mut acc = 0.0_f32;
    for comb in state.combs.iter_mut() {
        let len = comb.buf.len();
        let y = comb.buf[(comb.idx + len - 1) % len];
        comb.damp = y * (1.0 - damp) + comb.damp * damp;
        comb.buf[comb.idx] = input + comb.damp * fb;
        comb.idx = (comb.idx + 1) % len;
        acc += y;
    }
    let mut v = acc * 0.3;
    for ap in state.allpasses.iter_mut() {
        let len = ap.buf.len();
        let y = ap.buf[ap.idx];
        let out = -v + y;
        ap.buf[ap.idx] = v + y * 0.5;
        ap.idx = (ap.idx + 1) % len;
        v = out;
    }

    // The swell: the wet gain rises with the input envelope (slow attack).
    let env = state.env.process(input.abs());
    let target = (env * 12.0).min(1.0);
    let alpha = (-1.0 / (sr * (attack_ms / 1000.0).max(0.01))).exp();
    state.wet_gain += (target - state.wet_gain) * (1.0 - alpha);

    v * state.wet_gain
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(decay: f32, swell: f32) -> Params {
        Params { decay, swell }
    }

    #[test]
    fn burst_swells_in_then_decays() {
        // A 4 s burst triggers the swell: the wet is quiet at first (the
        // bloom is slow), much louder after the swell time, then decays.
        let sr = 44_100.0;
        let mut state = State::default();
        let n = (5.5 * sr) as usize;
        let burst = (4.0 * sr) as usize;
        let mut early = 0.0_f32;
        let mut mid = 0.0_f32;
        let mut late = 0.0_f32;
        for i in 0..n {
            let input = if i < burst { 0.4 } else { 0.0 };
            let out = process(input, &mut state, &params(0.7, 0.6), sr);
            if i < 4000 {
                early = early.max(out.abs());
            }
            if i > burst - sr as usize && i < burst - sr as usize / 2 {
                mid = mid.max(out.abs());
            }
            if i > n - sr as usize {
                late = late.max(out.abs());
            }
        }
        // The swell: early (before the bloom) is much quieter than mid.
        assert!(early < mid * 0.5, "the wet should bloom in: early {early} mid {mid}");
        assert!(mid > 0.03, "the bloomed tail should be audible, mid {mid}");
        assert!(late < mid, "and then decay: mid {mid} late {late}");
    }

    #[test]
    fn silence_stays_silent() {
        let mut state = State::default();
        for _ in 0..4410 {
            let out = process(0.0, &mut state, &params(0.7, 0.6), 44_100.0);
            assert!(out.abs() < 1e-6, "silence in, silence out");
        }
    }
}
