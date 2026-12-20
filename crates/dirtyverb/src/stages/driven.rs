//! Driven reverb stage.
//!
//! A comb/allpass reverb tank whose input is saturated by a drive stage —
//! the gritty "driven reverb" used for dark ambient textures. The drive
//! also saturates the feedback so the tail gets hairier as it decays.

use pedal_shared::{fast_tanh, lerp};

pub const NUM_COMBS: usize = 5;
pub const NUM_ALLPASS: usize = 2;

const COMB_TUNING: [usize; NUM_COMBS] = [739, 901, 1061, 1237, 1429];
const ALLPASS_TUNING: [usize; NUM_ALLPASS] = [193, 307];

pub const DEFAULT_MIX: f32 = 0.5;
pub const DEFAULT_DECAY: f32 = 0.6;
pub const DEFAULT_DRIVE: f32 = 0.3;
pub const DEFAULT_MASTER_DB: f32 = 0.0;

#[derive(Clone)]
struct Comb {
    buf: Vec<f32>,
    idx: usize,
    damp: f32,
}

#[derive(Clone)]
struct Allpass {
    buf: Vec<f32>,
    idx: usize,
}

/// Per-channel state.
#[derive(Clone)]
pub struct State {
    combs: [Comb; NUM_COMBS],
    allpasses: [Allpass; NUM_ALLPASS],
}

impl Default for State {
    fn default() -> Self {
        Self::new(44100.0)
    }
}

impl State {
    pub fn new(sr: f32) -> Self {
        let line = |n: usize| vec![0.0; ((n as f32 * sr / 44100.0).round() as usize).max(1)];
        Self {
            combs: COMB_TUNING.map(|n| Comb { buf: line(n), idx: 0, damp: 0.0 }),
            allpasses: ALLPASS_TUNING.map(|n| Allpass { buf: line(n), idx: 0 }),
        }
    }
    pub fn clear(&mut self) {
        for c in &mut self.combs {
            c.buf.fill(0.0);
            c.idx = 0;
            c.damp = 0.0;
        }
        for a in &mut self.allpasses {
            a.buf.fill(0.0);
            a.idx = 0;
        }
    }
}

/// Immutable per-sample parameters.
pub struct Params {
    /// Comb feedback 0..0.95.
    pub decay: f32,
    /// Tank drive 0..1 (saturation into the tank and its feedback).
    pub drive: f32,
}

/// Process one sample.
pub fn process(input: f32, state: &mut State, params: &Params, sample_rate: f32) -> f32 {
    let sr = sample_rate.max(1.0);
    let fb = params.decay.clamp(0.0, 0.95);
    let damp = 0.35_f32.powf(44100.0 / sr);
    let drive = params.drive.clamp(0.0, 1.0);

    // Drive the input into the tank.
    let driven = if drive > 0.001 {
        let g = 1.0 + drive * 4.0;
        lerp(input, fast_tanh(input * g), drive)
    } else {
        input
    };

    let mut acc = 0.0_f32;
    for comb in &mut state.combs {
        let active = comb.buf.len();
        let y = comb.buf[comb.idx];
        // Drive the feedback too (the tail gets hairier).
        let fb_sig = if drive > 0.001 {
            let gain = 1.0 + drive * 2.0;
            lerp(y, fast_tanh(y * gain) / gain, drive)
        } else {
            y
        };
        comb.damp = fb_sig * (1.0 - damp) + comb.damp * damp;
        comb.buf[comb.idx] = driven + comb.damp * fb;
        comb.idx = (comb.idx + 1) % active;
        acc += y;
    }
    let mut v = acc / NUM_COMBS as f32;
    for ap in &mut state.allpasses {
        let len = ap.buf.len();
        let y = ap.buf[ap.idx];
        let out = y - 0.5 * v;
        ap.buf[ap.idx] = v + out * 0.5;
        ap.idx = (ap.idx + 1) % len;
        v = out;
    }

    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(decay: f32, drive: f32) -> Params {
        Params { decay, drive }
    }

    #[test]
    fn first_reflection_tracks_rate_and_reset_clears_tank() {
        for sr in [44100.0, 48000.0, 96000.0] {
            let mut tank = State::new(sr);
            let p = params(0.95, 1.0);
            let first = (0..4000)
                .find(|&i| process(if i == 0 { 1.0 } else { 0.0 }, &mut tank, &p, sr) != 0.0);
            assert_eq!(first, Some((739.0 * sr / 44100.0).round() as usize));
            tank.clear();
            for _ in 0..5000 {
                assert_eq!(process(0.0, &mut tank, &p, sr), 0.0);
            }
        }
    }

    #[test]
    fn burst_rings_and_decays() {
        let sr = 44_100.0;
        let mut state = State::default();
        let n = (1.5 * sr) as usize;
        let mut early = 0.0_f32;
        let mut late = 0.0_f32;
        for i in 0..n {
            let input = if i < 64 { 0.4 } else { 0.0 };
            let out = process(input, &mut state, &params(0.7, 0.5), sr);
            if i < 4000 {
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
    fn drive_bounds_the_tank() {
        // A hot input through max drive stays bounded (the saturation).
        let sr = 44_100.0;
        let mut state = State::default();
        let mut peak = 0.0_f32;
        for i in 0..sr as usize {
            let input = 2.0 * (std::f32::consts::TAU * 220.0 * i as f32 / sr).sin();
            let out = process(input, &mut state, &params(0.5, 1.0), sr);
            peak = peak.max(out.abs());
        }
        assert!(peak < 1.5, "drive should bound the output, peak {peak}");
    }

    #[test]
    fn silence_stays_silent() {
        let mut state = State::default();
        for _ in 0..4410 {
            let out = process(0.0, &mut state, &params(0.7, 0.5), 44_100.0);
            assert!(out.abs() < 1e-6, "silence in, silence out");
        }
    }
}
