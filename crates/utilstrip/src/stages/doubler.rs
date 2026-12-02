//! ADT stereo doubler stage.
//!
//! Each channel runs its own interpolated delay line (like a second "tape
//! pass" in automatic double tracking), swept by a slow LFO. The two channel
//! LFOs are phase-offset by `width`, so the left and right copies drift
//! independently — the classic "two-tape-decks" widening effect. A shared
//! base delay keeps the reads away from zero, and the wet path is warmed by a
//! one-pole LP (the "tape color").

use pedal_shared::{
    lerp, lfo_process, one_pole_lp, rate_samples_pow2, read_ring, LfoParams, LfoShape, LfoState,
    TUNING_RATE,
};

/// Power-of-two ring buffer (~186 ms at 44.1 kHz) — doubler only needs ~20 ms.
pub const BUFFER_SIZE: usize = 8192;

pub const BASE_DELAY_MS: f32 = 8.0;
pub const DEFAULT_RATE_HZ: f32 = 0.5;
pub const DEFAULT_DEPTH: f32 = 0.7;
pub const DEFAULT_MIX: f32 = 1.0;
pub const DEFAULT_TONE: f32 = 0.6;

/// Per-channel doubler state.
#[derive(Clone)]
pub struct State {
    pub buffer: Vec<f32>,
    pub write_idx: usize,
    pub lfo: LfoState,
    /// LFO phase offset currently applied (radians).
    pub applied_phase_offset: f32,
    /// Tone-filter state on the wet path.
    pub wet_filter: f32,
}

impl State {
    /// State for `sample_rate`; the ring holds the base delay plus the LFO
    /// swing as a *time*, so it grows with the rate.
    pub fn new(sample_rate: f32) -> Self {
        Self {
            buffer: vec![0.0; rate_samples_pow2(BUFFER_SIZE, sample_rate)],
            write_idx: 0,
            lfo: LfoState::default(),
            applied_phase_offset: 0.0,
            wet_filter: 0.0,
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
    /// LFO rate in Hz (shared, phase-offset per channel).
    pub rate_hz: f32,
    /// Modulation depth 0..1 (ms of delay swing).
    pub depth: f32,
    /// LFO phase offset between channels in radians (0..PI).
    pub width: f32,
    /// Wet-path low-pass tone 0..1.
    pub tone: f32,
}

/// Map depth (0..1) to delay swing in ms.
pub fn depth_to_swing_ms(depth: f32) -> f32 {
    lerp(0.0, 6.0, depth.clamp(0.0, 1.0))
}

/// Process one sample. `side` is -1.0 for the left channel and +1.0 for the
/// right; the LFO phase offset flips with the side.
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
            smooth_time_s: 0.1,
        },
        sr,
    );

    // Delay time: base + LFO swing (kept positive).
    let delay_ms = (BASE_DELAY_MS + depth_to_swing_ms(params.depth) * (lfo * 0.5 + 0.5)).max(1.0);
    let delay_samples = delay_ms * sr / 1000.0;

    let read_pos = state.write_idx as f32 - delay_samples;
    let wet_raw = read_ring(&state.buffer, read_pos);

    let cutoff_hz = 350.0 + params.tone * 13_000.0;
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
    fn depth_zero_delays_without_modulation() {
        // depth = 0 => constant 8 ms delay: the wet output keeps the input
        // frequency (crossing-rate test), just delayed.
        let sr = 44_100.0;
        let mut state = State::default();
        let n = (0.5 * sr) as usize;
        let mut crossings = 0.0_f32;
        let mut prev = 0.0_f32;
        for i in 0..n {
            let input = (std::f32::consts::TAU * 660.0 * i as f32 / sr).sin();
            let out = process(input, &mut state, -1.0, &params(0.5, 0.0, 0.0, 1.0), sr);
            if i > 3000 && ((prev <= 0.0 && out > 0.0) || (prev >= 0.0 && out < 0.0)) {
                crossings += 1.0;
            }
            prev = out;
        }
        let hz = crossings / ((n - 3000) as f32 / sr);
        assert!(
            (hz - 1320.0).abs() / 1320.0 < 0.05,
            "660 Hz in, 660 Hz out (1320 crossings/s), got {hz}"
        );
    }

    #[test]
    fn channels_are_phase_shifted_by_width() {
        // width = PI -> the two channels' LFOs are 180° apart, so at any time
        // their instantaneous delay swings are opposite: one above base, one
        // below (sum of swings ~ 0).
        let sr = 44_100.0;
        let mut l = State::default();
        let mut r = State::default();
        let mut swing_sum = 0.0_f32;
        let n = (0.2 * sr) as usize;
        for i in 0..n {
            let input = (std::f32::consts::TAU * 440.0 * i as f32 / sr).sin();
            process(input, &mut l, -1.0, &params(0.5, 1.0, std::f32::consts::PI, 1.0), sr);
            process(input, &mut r, 1.0, &params(0.5, 1.0, std::f32::consts::PI, 1.0), sr);
            // The sine LFO sine outputs are 180° apart, so they cancel.
            swing_sum += l.lfo.phase.sin() + r.lfo.phase.sin();
        }
        let avg = swing_sum / n as f32;
        assert!(avg.abs() < 0.05, "anti-phase LFOs should cancel on average, avg {avg}");
    }
}
