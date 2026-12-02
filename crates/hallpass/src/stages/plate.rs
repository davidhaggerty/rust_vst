//! Plate reverb stage.
//!
//! A dense network of short combs + series allpasses tuned for the classic
//! *plate* character: fast attack, bright "sheen" tail, and a gentle
//! modulation from a slow LFO that nudges the comb reads (the metal's
//! flex). Complements the hall (SpaceReign) and spring (CoilReverb) tanks.
//!
//! Buffers are allocated once, when the box is activated, at the host's sample
//! rate: the tunings below are *times*, so a 96 kHz host gets rings twice as
//! long rather than a plate running at double speed.

use pedal_shared::{
    lfo_process, rate_samples, rate_samples_pow2, read_ring, LfoParams, LfoShape, LfoState,
    TUNING_RATE,
};

/// Pre-delay ring capacity at [`TUNING_RATE`], scaled to the host rate with
/// [`rate_samples_pow2`] because the ring mask needs a power of two.
pub const PREDELAY_CAP: usize = 8192;
pub const NUM_COMBS: usize = 6;
pub const NUM_ALLPASS: usize = 3;

/// Plate comb tunings (short, dense).
const COMB_TUNING: [usize; NUM_COMBS] = [823, 1003, 1147, 1283, 1427, 1601];
const ALLPASS_TUNING: [usize; NUM_ALLPASS] = [221, 337, 467];

pub const DEFAULT_MOD: f32 = 0.35;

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

/// Per-channel plate state.
#[derive(Clone)]
pub struct State {
    pub combs: Vec<Comb>,
    pub allpasses: Vec<Allpass>,
    /// Pre-delay ring (power of two).
    pub predelay: Vec<f32>,
    pub pre_idx: usize,
    pub lfo: LfoState,
}

impl State {
    /// Plate state for `sample_rate`; see the module note on why the tank
    /// lengths are rebuilt per rate.
    pub fn new(sample_rate: f32) -> Self {
        let sr = sample_rate.max(1.0);
        Self {
            combs: COMB_TUNING.iter().map(|&t| Comb::new(rate_samples(t, sr))).collect(),
            allpasses: ALLPASS_TUNING.iter().map(|&t| Allpass::new(rate_samples(t, sr))).collect(),
            predelay: vec![0.0; rate_samples_pow2(PREDELAY_CAP, sr)],
            pre_idx: 0,
            lfo: LfoState::default(),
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
    /// Decay feedback 0..0.95.
    pub decay: f32,
    /// Damping 0..1.
    pub damp: f32,
    /// Pre-delay in ms.
    pub pre_delay_ms: f32,
    /// Plate modulation 0..1.
    pub mod_amt: f32,
}

/// Process one sample.
pub fn process(input: f32, state: &mut State, params: &Params, sample_rate: f32) -> f32 {
    let sr = sample_rate.max(1.0);
    let fb = params.decay.clamp(0.0, 0.95);
    let damp = params.damp.clamp(0.0, 0.99);
    let mod_amt = params.mod_amt.clamp(0.0, 1.0);

    let lfo = lfo_process(
        &mut state.lfo,
        &LfoParams { rate_hz: 2.4, shape: LfoShape::Sine, free_run: true, smooth_time_s: 0.1 },
        sr,
    );

    // Pre-delay: write the dry, read the tank input after `ms`.
    let pre_samples =
        (params.pre_delay_ms * sr / 1000.0).clamp(0.0, state.predelay.len() as f32 * 0.5);
    state.predelay[state.pre_idx] = input;
    let input = read_ring(&state.predelay, state.pre_idx as f32 - pre_samples);
    state.pre_idx = (state.pre_idx + 1) & (state.predelay.len() - 1);

    let mut acc = 0.0_f32;
    for comb in state.combs.iter_mut() {
        let len = comb.buf.len();
        // Modulated fractional read (the plate flex).
        let wob = 1.0 + lfo * mod_amt * 0.008;
        let offset = len as f32 * wob;
        let pos = (comb.idx as f32 - offset).rem_euclid(len as f32);
        let i0 = pos.floor() as usize % len;
        let i1 = (i0 + 1) % len;
        let frac = pos - pos.floor();
        let y = comb.buf[i0] * (1.0 - frac) + comb.buf[i1] * frac;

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

    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(decay: f32, damp: f32, pre: f32, mod_amt: f32) -> Params {
        Params { decay, damp, pre_delay_ms: pre, mod_amt }
    }

    #[test]
    fn burst_rings_and_decays() {
        let sr = 44_100.0;
        let mut state = State::default();
        let n = (2.0 * sr) as usize;
        let mut early = 0.0_f32;
        let mut late = 0.0_f32;
        for i in 0..n {
            let input = if i < 64 { 0.25 } else { 0.0 };
            let out = process(input, &mut state, &params(0.6, 0.3, 12.0, 0.35), sr);
            if i < 5000 {
                early = early.max(out.abs());
            }
            if i > n - sr as usize {
                late = late.max(out.abs());
            }
        }
        assert!(early > 0.05, "the plate should ring, early {early}");
        assert!(late < early * 0.5, "the tail should decay, early {early} late {late}");
    }

    #[test]
    fn silence_stays_silent() {
        let mut state = State::default();
        for _ in 0..4410 {
            let out = process(0.0, &mut state, &params(0.6, 0.3, 12.0, 0.35), 44_100.0);
            assert!(out.abs() < 1e-6, "silence in, silence out");
        }
    }

    #[test]
    fn predelay_delays_the_ring() {
        // With a 20 ms pre-delay, the first significant output should arrive
        // later than with a 0 ms pre-delay (compare first large peaks).
        let sr = 44_100.0;
        let first_peak = |pre_ms: f32| {
            let mut state = State::default();
            let n = (0.2 * sr) as usize;
            for i in 0..n {
                let input = if i < 32 { 0.5 } else { 0.0 };
                let out = process(input, &mut state, &params(0.5, 0.2, pre_ms, 0.0), sr);
                if out.abs() > 0.05 {
                    return i;
                }
            }
            n
        };
        let fast = first_peak(0.0);
        let delayed = first_peak(20.0);
        assert!(delayed > fast + 200, "pre-delay should push the ring later: {fast} vs {delayed}");
    }
}
