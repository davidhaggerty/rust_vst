//! Optical / harmonic tremolo stage.
//!
//! Builds on the shared LFO from `pedal_shared` and adds the two classic
//! tremolo topologies:
//!
//! - **Optical**: the whole signal is gated by a sluggish, RC-smoothed gain
//!   signal, mimicking the warm lag of a photocell/rocker tremolo circuit.
//! - **Harmonic**: the signal is split at a crossover frequency; the low band
//!   is gated by `1 + depth*lfo` and the high band by `1 - depth*lfo`
//!   (the Fender "brown" harmonic tremolo trick), so the bands pulse in
//!   anti-phase.
//!
//! The two channels share a rate but can be phase-offset (`stereo_offset`)
//! for a wide, swirling field.

use nice_plug::prelude::Enum;
use pedal_shared::{fast_tanh, lerp, lfo_process, one_pole_lp, LfoParams, LfoShape, LfoState};

/// Optical (whole-band) vs harmonic (split-band anti-phase) tremolo.
#[derive(Enum, Clone, Copy, PartialEq, Eq, Debug)]
pub enum TremMode {
    #[id = "optical"]
    Optical,
    #[id = "harmonic"]
    Harmonic,
}

/// Per-channel tremolo state.
#[derive(Clone)]
pub struct State {
    pub lfo: LfoState,
    /// LFO phase offset currently applied to this channel (radians).
    pub applied_phase_offset: f32,
    /// Smoothed modulation signal in [-1, 1]; the smoothing mimics the
    /// photocell lag of real optical tremolo circuits.
    pub mod_smooth: f32,
    /// Low-band state for the harmonic-mode crossover filter.
    pub lp: f32,
}

impl Default for State {
    fn default() -> Self {
        Self { lfo: LfoState::default(), applied_phase_offset: 0.0, mod_smooth: 0.0, lp: 0.0 }
    }
}

/// Immutable per-sample parameters.
pub struct Params {
    /// LFO rate in Hz.
    pub rate_hz: f32,
    /// Tremolo depth 0..1.
    pub depth: f32,
    /// LFO waveform.
    pub shape: LfoShape,
    /// Optical or harmonic topology.
    pub mode: TremMode,
    /// Total LFO phase offset between channels in radians (0..PI); the left
    /// channel lags by half and the right leads by half.
    pub stereo_offset: f32,
    /// Pre-drive saturation 0..1.
    pub drive: f32,
}

/// Process one sample. `side` is -1.0 for the left channel and +1.0 for the
/// right channel (used to flip the LFO phase offset).
pub fn process(input: f32, state: &mut State, side: f32, params: &Params, sample_rate: f32) -> f32 {
    let sr = sample_rate.max(1.0);

    // Keep each channel's LFO phase offset current without fighting the phase
    // advance: shift the phase by the *delta* of the target offset. Left lags
    // by half the spread, right leads by half.
    let target_offset = side * params.stereo_offset * 0.5;
    let delta = target_offset - state.applied_phase_offset;
    if delta != 0.0 {
        state.lfo.phase = (state.lfo.phase + delta).rem_euclid(std::f32::consts::TAU);
        state.applied_phase_offset = target_offset;
    }

    let raw = lfo_process(
        &mut state.lfo,
        &LfoParams {
            rate_hz: params.rate_hz,
            shape: params.shape,
            free_run: true,
            smooth_time_s: 0.12,
        },
        sr,
    );

    // Optional pre-drive saturation (clean at 0).
    let driven = if params.drive > 0.001 {
        let gain = 1.0 + params.drive * 4.0;
        lerp(input, fast_tanh(input * gain), params.drive)
    } else {
        input
    };

    match params.mode {
        TremMode::Optical => {
            // Photocell-style lag on the gain control signal (~35 ms).
            let alpha = (-1.0 / (sr * 0.035)).exp();
            state.mod_smooth += (raw - state.mod_smooth) * (1.0 - alpha);
            // Map -1..1 to 0..1 and gate the whole signal.
            let m = state.mod_smooth * 0.5 + 0.5;
            let gain = 1.0 - params.depth.clamp(0.0, 1.0) * m;
            driven * gain
        }
        TremMode::Harmonic => {
            // Short smoothing just to keep the crossover modulation zipper-free.
            let alpha = (-1.0 / (sr * 0.012)).exp();
            state.mod_smooth += (raw - state.mod_smooth) * (1.0 - alpha);
            let m = state.mod_smooth;
            let depth = params.depth.clamp(0.0, 1.0);
            let lp = one_pole_lp(driven, state.lp, 700.0, sr);
            let hp = driven - lp;
            // Low band in-phase, high band inverted (brown circuit).
            (1.0 + depth * m) * lp + (1.0 - depth * m) * hp
        }
    }
}
