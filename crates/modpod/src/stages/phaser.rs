//! Analog-style phaser stage.
//!
//! A chain of identical first-order allpass filters is swept by an LFO; the
//! frequency-dependent phase shift summed against the dry signal produces the
//! classic moving notch comb. `regen` feeds a little of the swept signal back
//! into the chain to deepen the notches (Phase 90 style), and `mix` blends
//! dry/swept so the notches stay audible at any depth.
//!
//! Allpass topology (unit-gain, unconditionally stable for any cutoff):
//!
//! ```text
//! y[n] = -a x[n] + x[n-1] + a y[n-1],   a = (1 - g) / (1 + g),   g = tan(pi fc / sr)
//! ```
//!
//! The two channels share a rate but can be LFO phase-offset (`spread`) for a
//! wide stereo swirl.

use nice_plug::prelude::Enum;
use pedal_shared::{lfo_process, tone_to_cutoff, LfoParams, LfoShape, LfoState};

pub const MAX_STAGES: usize = 12;
pub const DEFAULT_CENTER: f32 = 0.45;
pub const DEFAULT_SPREAD: f32 = 0.55;

/// Number of allpass stages in the chain (each stage adds two notches).
#[derive(Enum, Clone, Copy, PartialEq, Eq, Debug)]
pub enum PhaserStages {
    #[id = "4"]
    Four,
    #[id = "6"]
    Six,
    #[id = "8"]
    Eight,
    #[id = "12"]
    Twelve,
}

impl PhaserStages {
    pub fn count(self) -> usize {
        match self {
            PhaserStages::Four => 4,
            PhaserStages::Six => 6,
            PhaserStages::Eight => 8,
            PhaserStages::Twelve => 12,
        }
    }
}

/// Per-channel phaser state.
#[derive(Clone)]
pub struct State {
    pub lfo: LfoState,
    /// LFO phase offset currently applied to this channel (radians).
    pub applied_phase_offset: f32,
    /// Allpass stage memories. Fixed-size so the audio thread never allocates.
    pub x: [f32; MAX_STAGES],
    pub y: [f32; MAX_STAGES],
    /// Last swept output sample (feedback tap).
    pub wet: f32,
}

impl Default for State {
    fn default() -> Self {
        Self {
            lfo: LfoState::default(),
            applied_phase_offset: 0.0,
            x: [0.0; MAX_STAGES],
            y: [0.0; MAX_STAGES],
            wet: 0.0,
        }
    }
}

/// Immutable per-sample parameters.
pub struct Params {
    /// LFO rate in Hz.
    pub rate_hz: f32,
    /// Sweep depth 0..1 (how many octaves the cutoff travels).
    pub depth: f32,
    /// Base cutoff position 0..1 (maps to ~180 Hz..4.2 kHz).
    pub center: f32,
    /// Regeneration/feedback 0..0.95.
    pub regen: f32,
    /// Dry/swept blend 0..1.
    pub mix: f32,
    /// Number of allpass stages to run.
    pub stages: usize,
    /// LFO phase offset between channels in radians (0..PI); the left channel
    /// lags by half and the right leads by half.
    pub spread: f32,
    /// Sweep waveform.
    pub shape: LfoShape,
}

/// Map a cutoff frequency to the allpass coefficient `a` in [0, 1).
#[inline]
pub fn fc_to_a(fc_hz: f32, sample_rate: f32) -> f32 {
    let sr = sample_rate.max(1.0);
    let fc = fc_hz.clamp(0.0, sr * 0.49);
    let g = (std::f32::consts::PI * fc / sr).tan();
    (1.0 - g) / (1.0 + g)
}

/// Process one sample. `side` is -1.0 for the left channel and +1.0 for the
/// right channel (used to flip the LFO phase offset).
pub fn process(input: f32, state: &mut State, side: f32, params: &Params, sample_rate: f32) -> f32 {
    let sr = sample_rate.max(1.0);

    // Keep each channel's LFO phase offset current without fighting the phase
    // advance: shift the phase by the *delta* of the target offset.
    let target_offset = side * params.spread * 0.5;
    let delta = target_offset - state.applied_phase_offset;
    if delta != 0.0 {
        state.lfo.phase = (state.lfo.phase + delta).rem_euclid(std::f32::consts::TAU);
        state.applied_phase_offset = target_offset;
    }

    let lfo = lfo_process(
        &mut state.lfo,
        &LfoParams {
            rate_hz: params.rate_hz,
            shape: params.shape,
            free_run: true,
            smooth_time_s: 0.05,
        },
        sr,
    );

    // Sweep the cutoff ±2 octaves around the base position at full depth.
    let fc_base = tone_to_cutoff(params.center, 180.0, 4200.0);
    let fc =
        (fc_base * 2.0_f32.powf(lfo * params.depth.clamp(0.0, 1.0) * 2.0)).max(20.0).min(sr * 0.45);
    let a = fc_to_a(fc, sr);

    // Feedback tap: previous swept sample back into the chain.
    let x = input + params.regen.clamp(0.0, 0.95) * state.wet;

    let n = params.stages.min(MAX_STAGES);
    let mut v = x;
    for i in 0..n {
        let out = -a * v + state.x[i] + a * state.y[i];
        state.x[i] = v;
        state.y[i] = out;
        v = out;
    }
    state.wet = v;

    // Crossfade dry/swept; notches are deepest where the phases cancel.
    input * (1.0 - params.mix.clamp(0.0, 1.0)) + state.wet * params.mix.clamp(0.0, 1.0)
}
