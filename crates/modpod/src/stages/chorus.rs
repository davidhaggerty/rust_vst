//! Analog-style chorus stage.
//!
//! The input is mixed with a short, LFO-modulated delay of itself: the
//! delayed copy's pitch wobbles slightly around the dry signal, producing the
//! thick "multiple voices" shimmer. The two channels share a rate but their
//! LFOs are phase-split by `width` (anti-phase at the maximum), which widens
//! the field the way a stereo chorus deck does. A warm LP on the wet path
//! keeps the comb from getting harsh.

use pedal_shared::{
    lfo_process, one_pole_lp, rate_samples_pow2, read_ring, LfoParams, LfoShape, LfoState,
};

/// Power-of-two ring buffer (~186 ms at 44.1 kHz).
pub const BUFFER_SIZE: usize = 8192;
/// Base delay the LFO swings around (ms).
pub const BASE_DELAY_MS: f32 = 12.0;

pub const DEFAULT_DEPTH: f32 = 0.5;
pub const DEFAULT_WIDTH: f32 = 0.7;
pub const DEFAULT_TONE: f32 = 0.6;
pub const DEFAULT_MIX: f32 = 0.5;

/// Per-channel chorus state.
#[derive(Clone)]
pub struct State {
    pub buffer: Vec<f32>,
    pub write_idx: usize,
    pub lfo: LfoState,
    pub applied_phase_offset: f32,
    pub wet_filter: f32,
}

impl State {
    /// State for `sample_rate`. The ring is a *duration*, so it grows with the
    /// rate; the mask and every read position follow `buffer.len()`.
    pub fn new(sample_rate: f32) -> Self {
        Self { buffer: vec![0.0; rate_samples_pow2(BUFFER_SIZE, sample_rate)], ..Self::default() }
    }
}

impl Default for State {
    fn default() -> Self {
        Self {
            buffer: vec![0.0; BUFFER_SIZE],
            write_idx: 0,
            lfo: LfoState::default(),
            applied_phase_offset: 0.0,
            wet_filter: 0.0,
        }
    }
}

/// Immutable per-sample parameters.
pub struct Params {
    /// LFO rate in Hz.
    pub rate_hz: f32,
    /// Modulation depth 0..1 -> up to 6 ms of swing.
    pub depth: f32,
    /// LFO phase split between channels in radians (0..PI).
    pub width: f32,
    /// Wet-path low-pass tone 0..1.
    pub tone: f32,
}

/// Map depth (0..1) to delay swing in ms.
pub fn depth_to_swing_ms(depth: f32) -> f32 {
    depth.clamp(0.0, 1.0) * 6.0
}

/// Process one sample. `side` is -1.0 (left) or +1.0 (right).
pub fn process(input: f32, state: &mut State, side: f32, params: &Params, sample_rate: f32) -> f32 {
    let sr = sample_rate.max(1.0);

    let target_offset = side * params.width * 0.5;
    let delta = target_offset - state.applied_phase_offset;
    if delta != 0.0 {
        state.lfo.phase = (state.lfo.phase + delta).rem_euclid(std::f32::consts::TAU);
        state.applied_phase_offset = target_offset;
    }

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

    let delay_ms = BASE_DELAY_MS + depth_to_swing_ms(params.depth) * (lfo * 0.5 + 0.5);
    let delay_samples = delay_ms * sr / 1000.0;

    let read_pos = state.write_idx as f32 - delay_samples;
    let wet_raw = read_ring(&state.buffer, read_pos);

    let cutoff_hz = 400.0 + params.tone * 12_000.0;
    state.wet_filter = one_pole_lp(wet_raw, state.wet_filter, cutoff_hz, sr);
    let wet = state.wet_filter;

    state.buffer[state.write_idx] = input;
    state.write_idx = (state.write_idx + 1) & (state.buffer.len() - 1);

    wet
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(rate: f32, depth: f32, width: f32, tone: f32) -> Params {
        Params { rate_hz: rate, depth, width, tone }
    }

    #[test]
    fn depth_zero_preserves_frequency() {
        // depth = 0 => constant delay: wet output keeps the input pitch.
        let sr = 44_100.0;
        let mut state = State::default();
        let n = (0.5 * sr) as usize;
        let mut crossings = 0.0_f32;
        let mut prev = 0.0_f32;
        for i in 0..n {
            let input = (std::f32::consts::TAU * 440.0 * i as f32 / sr).sin();
            let out = process(input, &mut state, -1.0, &params(0.8, 0.0, 0.0, 1.0), sr);
            if i > 3000 && ((prev <= 0.0 && out > 0.0) || (prev >= 0.0 && out < 0.0)) {
                crossings += 1.0;
            }
            prev = out;
        }
        let hz = crossings / ((n - 3000) as f32 / sr);
        assert!(
            (hz - 880.0).abs() / 880.0 < 0.05,
            "440 Hz in, 440 Hz out (880 crossings/s), got {hz}"
        );
    }

    #[test]
    fn width_splits_lfo_phases() {
        // width = PI => channel LFOs are anti-phase: their sines cancel on
        // average.
        let sr = 44_100.0;
        let mut l = State::default();
        let mut r = State::default();
        let mut sum = 0.0_f32;
        let n = (0.2 * sr) as usize;
        for i in 0..n {
            let input = (std::f32::consts::TAU * 440.0 * i as f32 / sr).sin();
            process(input, &mut l, -1.0, &params(0.8, 1.0, std::f32::consts::PI, 1.0), sr);
            process(input, &mut r, 1.0, &params(0.8, 1.0, std::f32::consts::PI, 1.0), sr);
            sum += l.lfo.phase.sin() + r.lfo.phase.sin();
        }
        let avg = sum / n as f32;
        assert!(avg.abs() < 0.05, "anti-phase LFOs should cancel, avg {avg}");
    }
}
