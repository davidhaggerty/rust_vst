//! Beat-synced tremolo stage.
//!
//! The shared LFO drives an optical-style tremolo, but its rate is derived
//! from a BPM + subdivision instead of a free-running Hz value — the classic
//! "sync tremolo" used for rhythmic chopping in electronic/indie tones.
//! The rate is refreshed per block via `sync_rate_hz` so the subdivision
//! math lives in one place and is unit-testable.

use nice_plug::prelude::Enum;
use pedal_shared::{lfo_process, LfoParams, LfoShape, LfoState};

/// Subdivision of the beat for the trem rate.
#[derive(Enum, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Subdivision {
    #[id = "1/2"]
    Half,
    #[id = "1/4"]
    Quarter,
    #[id = "1/8"]
    Eighth,
    #[id = "1/16"]
    Sixteenth,
    #[id = "1/8T"]
    EighthTriplet,
    #[id = "1/16T"]
    SixteenthTriplet,
}

/// Tremolo LFO shape.
#[derive(Enum, Clone, Copy, PartialEq, Eq, Debug)]
pub enum TremShape {
    #[id = "sine"]
    Sine,
    #[id = "triangle"]
    Triangle,
}

impl TremShape {
    fn to_lfo(self) -> LfoShape {
        match self {
            TremShape::Sine => LfoShape::Sine,
            TremShape::Triangle => LfoShape::Triangle,
        }
    }
}

/// Per-channel state.
#[derive(Clone, Default)]
pub struct State {
    pub lfo: LfoState,
    /// Smoothed modulation signal (photocell lag).
    pub mod_smooth: f32,
    /// LFO phase offset currently applied.
    pub applied_offset: f32,
}

/// Immutable per-sample parameters.
pub struct Params {
    /// Tremolo rate in Hz (already derived from BPM + subdivision).
    pub rate_hz: f32,
    /// Depth 0..1.
    pub depth: f32,
    /// LFO phase offset between channels (radians).
    pub width: f32,
    /// LFO shape.
    pub shape: TremShape,
}

/// Tremolo rate in Hz for a BPM and subdivision.
pub fn sync_rate_hz(bpm: f32, subdiv: Subdivision) -> f32 {
    let beat_hz = bpm.max(1.0) / 60.0;
    match subdiv {
        Subdivision::Half => beat_hz / 2.0,
        Subdivision::Quarter => beat_hz,
        Subdivision::Eighth => beat_hz * 2.0,
        Subdivision::Sixteenth => beat_hz * 4.0,
        Subdivision::EighthTriplet => beat_hz * 3.0,
        Subdivision::SixteenthTriplet => beat_hz * 6.0,
    }
}

/// Process one sample. `side` is -1.0 (left) or +1.0 (right).
pub fn process(input: f32, state: &mut State, side: f32, params: &Params, sample_rate: f32) -> f32 {
    let sr = sample_rate.max(1.0);

    let target_offset = side * params.width * 0.5;
    let delta = target_offset - state.applied_offset;
    if delta != 0.0 {
        state.lfo.phase = (state.lfo.phase + delta).rem_euclid(std::f32::consts::TAU);
        state.applied_offset = target_offset;
    }

    let raw = lfo_process(
        &mut state.lfo,
        &LfoParams {
            rate_hz: params.rate_hz,
            shape: params.shape.to_lfo(),
            free_run: true,
            smooth_time_s: 0.05,
        },
        sr,
    );

    // Photocell-style lag on the gain signal.
    let alpha = (-1.0 / (sr * 0.035)).exp();
    state.mod_smooth += (raw - state.mod_smooth) * (1.0 - alpha);
    let m = state.mod_smooth * 0.5 + 0.5;
    let gain = 1.0 - params.depth.clamp(0.0, 1.0) * m;

    input * gain
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subdivision_rates_are_musical() {
        // 120 BPM = 2 beats/s: 1/4 trembles at 2 Hz, 1/8 at 4 Hz, etc.
        let quarter = sync_rate_hz(120.0, Subdivision::Quarter);
        assert!((quarter - 2.0).abs() < 1e-4, "quarter should be 2 Hz, got {quarter}");
        let eighth = sync_rate_hz(120.0, Subdivision::Eighth);
        assert!((eighth - 4.0).abs() < 1e-4, "eighth should be 4 Hz, got {eighth}");
        let triplet = sync_rate_hz(120.0, Subdivision::EighthTriplet);
        assert!((triplet - 6.0).abs() < 1e-4, "8th triplet should be 6 Hz, got {triplet}");
        // BPM scales linearly.
        let slow = sync_rate_hz(60.0, Subdivision::Quarter);
        assert!((slow - 1.0).abs() < 1e-4, "60 BPM quarter should be 1 Hz, got {slow}");
    }

    #[test]
    fn depth_zero_is_passthrough() {
        let mut state = State::default();
        let input = 0.3;
        let out = process(
            input,
            &mut state,
            -1.0,
            &Params { rate_hz: 2.0, depth: 0.0, width: 0.0, shape: TremShape::Sine },
            44_100.0,
        );
        assert!((out - input).abs() < 1e-4, "depth 0 should pass through, got {out}");
    }
}
