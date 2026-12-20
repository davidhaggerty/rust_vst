//! Envelope/LFO fusion filter stage.
//!
//! A multi-mode SVF whose cutoff is driven by a blend of two modulation
//! sources: the input envelope (auto-wah style) and a slow LFO (sweep style).
//! `source` moves between them; `depth` sets how far the cutoff travels.

use nice_plug::prelude::Enum;
use pedal_shared::{
    lfo_process, svf_process, tone_to_cutoff, EnvelopeFollower, LfoParams, LfoShape, LfoState,
    SvfMode, SvfState,
};

pub const DEFAULT_SOURCE: f32 = 0.5;

/// Filter mode.
#[derive(Enum, Clone, Copy, PartialEq, Eq, Debug)]
pub enum FilterMode {
    #[id = "band"]
    Band,
    #[id = "low"]
    Low,
    #[id = "high"]
    High,
}

impl FilterMode {
    fn to_svf(self) -> SvfMode {
        match self {
            FilterMode::Band => SvfMode::BandPass,
            FilterMode::Low => SvfMode::LowPass,
            FilterMode::High => SvfMode::HighPass,
        }
    }
}

/// Per-channel state.
#[derive(Clone, Default)]
pub struct State {
    pub env: EnvelopeFollower,
    envelope_config: (f32, f32, f32),
    pub lfo: LfoState,
    pub svf: SvfState,
}

/// Immutable per-sample parameters.
pub struct Params {
    /// Modulation source blend 0..1 (0 = envelope, 1 = LFO).
    pub source: f32,
    pub attack_ms: f32,
    pub release_ms: f32,
    /// Sweep depth 0..1.
    pub depth: f32,
    /// LFO rate in Hz.
    pub rate_hz: f32,
    /// Resonance 0..1.
    pub q: f32,
    /// Filter mode.
    pub mode: FilterMode,
    /// Dry/wet blend 0..1.
    pub mix: f32,
}

/// Process one sample.
pub fn process(input: f32, state: &mut State, params: &Params, sample_rate: f32) -> f32 {
    let sr = sample_rate.max(1.0);

    let config = (sr, params.attack_ms, params.release_ms);
    if state.envelope_config != config {
        if state.envelope_config.0 != sr {
            state.env.set_sample_rate(sr);
        }
        state.env.set_times(params.attack_ms, params.release_ms);
        state.envelope_config = config;
    }
    let env = state.env.process(input.abs());
    let lfo = lfo_process(
        &mut state.lfo,
        &LfoParams {
            rate_hz: params.rate_hz,
            shape: LfoShape::Sine,
            free_run: true,
            smooth_time_s: 0.08,
        },
        sr,
    );

    // Blend the sources: env in [0,1], lfo in [-1,1] mapped to [0,1].
    let lfo01 = lfo * 0.5 + 0.5;
    let source = params.source.clamp(0.0, 1.0);
    let mod_signal = lerp_v(env, lfo01, source);

    // Sweep the cutoff around a base by the depth.
    let base = tone_to_cutoff(0.45, 250.0, 2500.0);
    let cutoff = (base * 2.0_f32.powf((mod_signal - 0.5) * params.depth.clamp(0.0, 1.0) * 4.0))
        .max(60.0)
        .min(sr * 0.45);

    let wet = svf_process(input, &mut state.svf, cutoff, params.q, params.mode.to_svf(), sr);

    let mix = params.mix.clamp(0.0, 1.0);
    input * (1.0 - mix) + wet * mix
}

#[inline]
fn lerp_v(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(source: f32, depth: f32, rate: f32, q: f32, mode: FilterMode) -> Params {
        Params {
            source,
            depth,
            rate_hz: rate,
            q,
            mode,
            mix: 1.0,
            attack_ms: 5.0,
            release_ms: 100.0,
        }
    }

    #[test]
    fn envelope_times_follow_the_host_rate_and_knobs() {
        let mut p = params(0.0, 0.5, 1.0, 0.2, FilterMode::Low);
        for sr in [44100, 48000, 96000] {
            let mut state = State::default();
            p.attack_ms = 10.0;
            for _ in 0..sr / 100 {
                process(1.0, &mut state, &p, sr as f32);
            }
            let peak = state.env.envelope;
            assert!((peak - (1.0 - (-1.0_f32).exp())).abs() < 0.001);
            p.release_ms = 20.0;
            for _ in 0..sr / 50 {
                process(0.0, &mut state, &p, sr as f32);
            }
            assert!((state.env.envelope / peak - (-1.0_f32).exp()).abs() < 0.001);
        }
    }

    #[test]
    fn envelope_source_tracks_the_input() {
        // source 0 (envelope): a loud constant input should sweep the cutoff
        // up — the band-pass at the swept cutoff lets a high tone through
        // more than with a quiet input.
        let sr = 44_100.0;
        let run = |amp: f32| {
            let mut state = State::default();
            let n = (0.4 * sr) as usize;
            let mut peak = 0.0_f32;
            for i in 0..n {
                let input = amp * (std::f32::consts::TAU * 1500.0 * i as f32 / sr).sin();
                let out =
                    process(input, &mut state, &params(0.0, 1.0, 0.5, 0.5, FilterMode::Band), sr);
                peak = peak.max(out.abs());
            }
            peak
        };
        let loud = run(0.8);
        let quiet = run(0.02);
        assert!(loud > quiet * 1.5, "envelope source should open with level: {loud} vs {quiet}");
    }

    #[test]
    fn silence_stays_silent() {
        let mut state = State::default();
        for _ in 0..4410 {
            let out =
                process(0.0, &mut state, &params(0.5, 0.7, 0.5, 0.5, FilterMode::Low), 44_100.0);
            assert!(out.abs() < 1e-6, "silence in, silence out");
        }
    }
}
