//! Gated reverb stage.
//!
//! A compact comb/allpass reverb whose tail is chopped by an envelope-driven
//! gate: after the input transient the tail rings, then the gate closes with
//! the `hold`/`release` settings — the huge 80s gated-snare sound. The gate
//! re-arms instantly on the next hit.

use pedal_shared::{rate_samples, EnvelopeFollower, TUNING_RATE};

pub const NUM_COMBS: usize = 5;
pub const NUM_ALLPASS: usize = 2;

const COMB_TUNING: [usize; NUM_COMBS] = [723, 887, 1013, 1191, 1393];
const ALLPASS_TUNING: [usize; NUM_ALLPASS] = [203, 313];

pub const DEFAULT_HOLD_MS: f32 = 120.0;
pub const DEFAULT_RELEASE_MS: f32 = 40.0;

#[derive(Clone)]
pub(crate) struct Comb {
    /// Exactly the comb's delay length: the ring *is* the length, so a comb
    /// sized for one sample rate cannot be indexed past its end by another.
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
    /// Current gate gain.
    pub gate: f32,
    /// Samples remaining the gate stays open after the input drops.
    pub hold_counter: f32,
    last_sr: f32,
    last_release_ms: f32,
}

impl State {
    /// Tank state for `sample_rate`. The tunings are times, so they are
    /// rebuilt per rate: without this a 96 kHz host gets a tank with half the
    /// reflection delays, which is a different (much smaller) room.
    pub fn new(sample_rate: f32) -> Self {
        let sr = sample_rate.max(1.0);
        Self {
            combs: COMB_TUNING.iter().map(|&t| Comb::new(rate_samples(t, sr))).collect(),
            allpasses: ALLPASS_TUNING.iter().map(|&t| Allpass::new(rate_samples(t, sr))).collect(),
            env: EnvelopeFollower::new(3.0, 30.0, pedal_shared::EnvFollowerMode::Peak, sr),
            gate: 1.0,
            hold_counter: 0.0,
            last_sr: sr,
            last_release_ms: 0.0,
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
    /// Hold time in ms (how long the gate stays open after the trigger).
    pub hold_ms: f32,
    /// Release in ms (how fast the gate closes).
    pub release_ms: f32,
}

/// Process one sample.
pub fn process(input: f32, state: &mut State, params: &Params, sample_rate: f32) -> f32 {
    let sr = sample_rate.max(1.0);

    if (sr - state.last_sr).abs() > 0.5 {
        state.env.set_sample_rate(sr);
        state.last_sr = sr;
    }
    if (params.release_ms - state.last_release_ms).abs() > 0.5 {
        state.env.set_times(3.0, params.release_ms);
        state.last_release_ms = params.release_ms;
    }

    let fb = params.decay.clamp(0.0, 0.95);
    let damp = 0.35;

    // Reverb tank (short combs + allpasses).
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

    // Gate: triggered by the input envelope; the hold counter keeps it open
    // for `hold` ms after the input drops, then the gate closes with the
    // release time constant.
    let env = state.env.process(input.abs());
    let hold_samples = (params.hold_ms * sr / 1000.0).max(1.0);
    let trigger = env > 0.01;
    state.hold_counter = if trigger { hold_samples } else { (state.hold_counter - 1.0).max(0.0) };

    let target = if trigger || state.hold_counter > 0.0 { 1.0 } else { 0.0 };
    let tau = (params.release_ms / 1000.0).max(0.002);
    let alpha = (-1.0 / (sr * tau)).exp();
    state.gate += (target - state.gate) * (1.0 - alpha);

    v * state.gate
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(decay: f32, hold: f32, release: f32) -> Params {
        Params { decay, hold_ms: hold, release_ms: release }
    }

    #[test]
    fn burst_rings_then_the_gate_cuts_the_tail() {
        let sr = 44_100.0;
        let mut state = State::default();
        let n = (1.5 * sr) as usize;
        let mut early = 0.0_f32;
        let mut late = 0.0_f32;
        for i in 0..n {
            let input = if i < 64 { 0.4 } else { 0.0 };
            let out = process(input, &mut state, &params(0.7, 80.0, 30.0), sr);
            if i < 4000 {
                early = early.max(out.abs());
            }
            if i > n - sr as usize {
                late = late.max(out.abs());
            }
        }
        assert!(early > 0.05, "the reverb should ring, early {early}");
        assert!(
            late < early * 0.2,
            "the gate should chop the tail hard, early {early} late {late}"
        );
    }

    #[test]
    fn silence_stays_silent() {
        let mut state = State::default();
        for _ in 0..4410 {
            let out = process(0.0, &mut state, &params(0.7, 80.0, 30.0), 44_100.0);
            assert!(out.abs() < 1e-6, "silence in, silence out");
        }
    }
}
