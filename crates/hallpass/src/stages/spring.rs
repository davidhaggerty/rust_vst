//! Spring reverb tank stage.
//!
//! A compact emulation of the classic spring tank: four modulated comb
//! "spring modes" (each with its own slight pitch wobble from a shared slow
//! LFO) feed a series allpass that smears the tail into the familiar metallic
//! "boing". Damping inside the comb loops darkens the decay, and a drive
//! stage before the tank adds the characteristic spring "crack" on hard
//! transients.

use pedal_shared::{
    fast_tanh, lerp, lfo_process, rate_samples, LfoParams, LfoShape, LfoState, TUNING_RATE,
};

pub const NUM_MODES: usize = 4;

/// Spring mode base tunings (samples at 44.1k; prime-ish).
const MODE_TUNING: [usize; NUM_MODES] = [908, 1237, 1533, 2017];
const ALLPASS_TUNING: [usize; 2] = [311, 503];

pub const DEFAULT_DECAY: f32 = 0.45;
pub const DEFAULT_DAMP: f32 = 0.4;
pub const DEFAULT_WOBBLE: f32 = 0.4;
pub const DEFAULT_DRIVE: f32 = 0.2;

#[derive(Clone)]
pub(crate) struct Mode {
    buf: Vec<f32>,
    idx: usize,
    damp: f32,
}

impl Mode {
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

/// Per-channel spring state.
#[derive(Clone)]
pub struct State {
    pub modes: Vec<Mode>,
    pub allpasses: Vec<Allpass>,
    pub lfo: LfoState,
}

impl State {
    /// Spring state for `sample_rate`. The mode tunings are spring *lengths*,
    /// so they scale with the rate; a 96 kHz host otherwise gets a spring half
    /// the length, which twangs instead of boinging.
    pub fn new(sample_rate: f32) -> Self {
        let sr = sample_rate.max(1.0);
        Self {
            modes: MODE_TUNING.iter().map(|&t| Mode::new(rate_samples(t, sr))).collect(),
            allpasses: ALLPASS_TUNING.iter().map(|&t| Allpass::new(rate_samples(t, sr))).collect(),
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
    /// Decay/feedback 0..0.95.
    pub decay: f32,
    /// Damping 0..1 (darker tail at 1).
    pub damp: f32,
    /// Spring wobble 0..1 (LFO pitch modulation amount).
    pub wobble: f32,
    /// Pre-tank drive 0..1.
    pub drive: f32,
}

/// Process one sample.
pub fn process(input: f32, state: &mut State, params: &Params, sample_rate: f32) -> f32 {
    let sr = sample_rate.max(1.0);
    let fb = params.decay.clamp(0.0, 0.95);
    let damp = params.damp.clamp(0.0, 0.99);
    let wobble = params.wobble.clamp(0.0, 1.0);

    // Slow wobble LFO (the spring's mechanical flutter).
    let lfo = lfo_process(
        &mut state.lfo,
        &LfoParams { rate_hz: 3.1, shape: LfoShape::Sine, free_run: true, smooth_time_s: 0.1 },
        sr,
    );

    // Drive: hard transients "crack" the spring.
    let driven = if params.drive > 0.001 {
        let g = 1.0 + params.drive * 4.0;
        lerp(input, fast_tanh(input * g), params.drive)
    } else {
        input
    };

    // Tank: modulated combs (spring modes) + 2 series allpasses.
    let mut acc = 0.0_f32;
    for mode in state.modes.iter_mut() {
        let len = mode.buf.len();
        // Wobble modulates the read position a fraction of a percent.
        let wob = 1.0 + lfo * wobble * 0.012;
        let read_frac = len as f32 * wob;
        let pos = (mode.idx as f32 - read_frac).rem_euclid(len as f32);
        let i0 = pos.floor() as usize % len;
        let i1 = (i0 + 1) % len;
        let frac = pos - pos.floor();
        let y = mode.buf[i0] * (1.0 - frac) + mode.buf[i1] * frac;

        mode.damp = y * (1.0 - damp) + mode.damp * damp;
        mode.buf[mode.idx] = driven + mode.damp * fb;
        mode.idx = (mode.idx + 1) % len;
        acc += y;
    }

    let mut v = acc * 0.25;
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

    #[test]
    fn impulse_produces_decaying_tail() {
        let sr = 44_100.0;
        let mut state = State::default();
        let params = Params { decay: 0.6, damp: 0.4, wobble: 0.4, drive: 0.2 };
        let n = (2.0 * sr) as usize;
        let mut early = 0.0_f32;
        let mut late = 0.0_f32;
        for i in 0..n {
            // A short 64-sample burst (a real transient), since fractional
            // wobbled reads mostly miss a single-sample impulse.
            let input = if i < 64 { 0.25 } else { 0.0 };
            let out = process(input, &mut state, &params, sr);
            if i < 5000 {
                early = early.max(out.abs());
            }
            if i > n - sr as usize {
                late = late.max(out.abs());
            }
        }
        assert!(early > 0.05, "the tank should ring, early {early}");
        assert!(late < early * 0.5, "the tail should decay, early {early} late {late}");
    }

    #[test]
    fn silence_stays_silent() {
        let mut state = State::default();
        let params = Params { decay: 0.6, damp: 0.4, wobble: 0.4, drive: 0.2 };
        for _ in 0..4410 {
            let out = process(0.0, &mut state, &params, 44_100.0);
            assert!(out.abs() < 1e-6, "silence in, silence out");
        }
    }
}
