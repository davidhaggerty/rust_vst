//! LFO sweep filter stage.
//!
//! A multi-mode SVF (band/low/high/notch) whose cutoff is swept by a slow
//! LFO around a base position — the synth-style "filter sweep" pedal. `depth`
//! sets how many octaves the sweep travels, `shape` picks sine/triangle/S&H
//! motion, and the wet path blends back with dry. The SVF is the shared ZDF
//! implementation, unconditionally stable at any resonance.

use nice_plug::prelude::Enum;
use pedal_shared::{
    lfo_process, svf_process, tone_to_cutoff, LfoParams, LfoShape, LfoState, SvfMode, SvfState,
};

pub const DEFAULT_DEPTH: f32 = 0.7;

/// Filter mode selector.
#[derive(Enum, Clone, Copy, PartialEq, Eq, Debug)]
pub enum FilterMode {
    #[id = "band"]
    Band,
    #[id = "low"]
    Low,
    #[id = "high"]
    High,
    #[id = "notch"]
    Notch,
}

impl FilterMode {
    fn to_svf(self) -> SvfMode {
        match self {
            FilterMode::Band => SvfMode::BandPass,
            FilterMode::Low => SvfMode::LowPass,
            FilterMode::High => SvfMode::HighPass,
            FilterMode::Notch => SvfMode::Notch,
        }
    }
}

/// LFO shape for the sweep.
#[derive(Enum, Clone, Copy, PartialEq, Eq, Debug)]
pub enum SweepShape {
    #[id = "sine"]
    Sine,
    #[id = "triangle"]
    Triangle,
    #[id = "samp-hold"]
    SampleHold,
}

impl SweepShape {
    fn to_lfo(self) -> LfoShape {
        match self {
            SweepShape::Sine => LfoShape::Sine,
            SweepShape::Triangle => LfoShape::Triangle,
            SweepShape::SampleHold => LfoShape::SampleAndHold,
        }
    }
}

/// Per-channel state.
#[derive(Clone, Default)]
pub struct State {
    pub lfo: LfoState,
    pub svf: SvfState,
}

/// Immutable per-sample parameters.
pub struct Params {
    /// Base cutoff position 0..1 (200 Hz..4 kHz).
    pub base: f32,
    /// LFO sweep depth 0..1 (octaves around the base).
    pub depth: f32,
    /// LFO rate in Hz.
    pub rate_hz: f32,
    /// Resonance 0..1.
    pub res: f32,
    /// Filter mode.
    pub mode: FilterMode,
    /// LFO waveform.
    pub shape: SweepShape,
    /// Dry/wet blend 0..1.
    pub mix: f32,
}

/// Current cutoff for the given LFO value (shared with the UI scope).
pub fn cutoff_for(base: f32, lfo: f32, depth: f32, sr: f32) -> f32 {
    let base_hz = tone_to_cutoff(base, 200.0, 4000.0);
    (base_hz * 2.0_f32.powf(lfo * depth.clamp(0.0, 1.0) * 2.0)).max(40.0).min(sr * 0.45)
}

/// Process one sample.
pub fn process(input: f32, state: &mut State, params: &Params, sample_rate: f32) -> f32 {
    let sr = sample_rate.max(1.0);

    let lfo = lfo_process(
        &mut state.lfo,
        &LfoParams {
            rate_hz: params.rate_hz,
            shape: params.shape.to_lfo(),
            free_run: true,
            smooth_time_s: 0.08,
        },
        sr,
    );

    let cutoff = cutoff_for(params.base, lfo, params.depth, sr);
    let wet = svf_process(input, &mut state.svf, cutoff, params.res, params.mode.to_svf(), sr);

    let mix = params.mix.clamp(0.0, 1.0);
    input * (1.0 - mix) + wet * mix
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(
        base: f32,
        depth: f32,
        rate: f32,
        res: f32,
        mode: FilterMode,
        shape: SweepShape,
    ) -> Params {
        Params { base, depth, rate_hz: rate, res, mode, shape, mix: 1.0 }
    }

    #[test]
    fn cutoff_sweeps_with_lfo() {
        // The same base must produce a lower cutoff at lfo = -1 than +1.
        let low = cutoff_for(0.4, -1.0, 1.0, 44_100.0);
        let high = cutoff_for(0.4, 1.0, 1.0, 44_100.0);
        assert!(low < high, "LFO should sweep the cutoff: {low} vs {high}");
        // Depth 0 pins the cutoff to the base regardless of the LFO.
        let a = cutoff_for(0.4, -1.0, 0.0, 44_100.0);
        let b = cutoff_for(0.4, 1.0, 0.0, 44_100.0);
        assert!((a - b).abs() < 0.01, "depth 0 should pin the cutoff: {a} vs {b}");
    }

    #[test]
    fn low_mode_passes_bass_boosts_at_resonance() {
        // A 2 kHz tone: with the base at 4 kHz the LP is wide open, while at
        // 200 Hz it is far into the stopband.
        let sr = 44_100.0;
        let run = |base: f32| {
            let mut state = State::default();
            let p = params(base, 0.0, 0.5, 0.6, FilterMode::Low, SweepShape::Sine);
            let n = (0.3 * sr) as usize;
            let mut peak = 0.0_f32;
            for i in 0..n {
                let input = (std::f32::consts::TAU * 2000.0 * i as f32 / sr).sin();
                let out = process(input, &mut state, &p, sr);
                peak = peak.max(out.abs());
            }
            peak
        };
        let open = run(1.0); // cutoff 4 kHz -> the 2 kHz tone passes
        let closed = run(0.0); // cutoff 200 Hz -> the 2 kHz tone is stopped
        assert!(open > closed * 10.0, "open {open} should far exceed closed {closed}");
    }
}
