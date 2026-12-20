//! Tape-style flanger stage.
//!
//! A swept tape head crosses a fixed 10 ms reference head. Both are causal;
//! neither head changes polarity at the crossing.
//! - **Regen**: a little of the (toned) wet signal feeds back into the buffer
//!   for metallic, resonant combing.
//!
//! The buffer is a fixed power-of-two ring (8192 samples, ~170 ms at 48 kHz),
//! read with linear interpolation via `pedal_shared::read_ring`.

use pedal_shared::{
    lerp, lfo_process, one_pole_lp, rate_samples_pow2, read_ring, LfoParams, LfoShape, LfoState,
};

/// Power-of-two buffer: required by `read_ring`. ~170 ms at 48 kHz.
pub const MAX_DELAY_SAMPLES: usize = 8192;

pub const DEFAULT_MANUAL: f32 = 0.45;
pub const DEFAULT_REGEN: f32 = 0.35;

/// Signed base delay time in ms (relative to the reference head).
pub const MANUAL_MIN_MS: f32 = -10.0;
pub const MANUAL_MAX_MS: f32 = 15.0;

/// Per-channel flanger state.
#[derive(Clone)]
pub struct State {
    /// Delay ring buffer (allocated once; never on the audio thread).
    pub buffer: Vec<f32>,
    pub write_idx: usize,
    reference: Vec<f32>,
    pub dry: f32,
    pub lfo: LfoState,
    /// LFO phase offset currently applied to this channel (radians).
    pub applied_phase_offset: f32,
    /// Tone-filter state on the wet path.
    pub wet_filter: f32,
    /// Wet signal from the previous sample (feedback tap).
    pub fb_tap: f32,
}

impl State {
    /// State for `sample_rate`; the flanger's line is a duration, so it grows
    /// with the rate instead of covering half the time at 96 kHz.
    pub fn new(sample_rate: f32) -> Self {
        Self {
            buffer: vec![0.0; rate_samples_pow2(MAX_DELAY_SAMPLES, sample_rate)],
            reference: vec![0.0; rate_samples_pow2(MAX_DELAY_SAMPLES, sample_rate)],
            ..Self::default()
        }
    }
}

impl Default for State {
    fn default() -> Self {
        Self {
            buffer: vec![0.0; MAX_DELAY_SAMPLES],
            write_idx: 0,
            reference: vec![0.0; MAX_DELAY_SAMPLES],
            dry: 0.0,
            lfo: LfoState::default(),
            applied_phase_offset: 0.0,
            wet_filter: 0.0,
            fb_tap: 0.0,
        }
    }
}

/// Immutable per-sample parameters.
pub struct Params {
    /// LFO rate in Hz.
    pub rate_hz: f32,
    /// LFO depth 0..1 (up to 10 ms of travel).
    pub depth: f32,
    /// Manual delay position 0..1 -> signed ms in [MANUAL_MIN, MANUAL_MAX].
    pub manual: f32,
    /// Regeneration/feedback 0..0.9.
    pub regen: f32,
    /// Dry/wet blend 0..1.
    pub mix: f32,
    /// Wet-path low-pass tone 0..1 (1 = bright).
    pub tone: f32,
    /// LFO phase offset between channels in radians (0..PI).
    pub width: f32,
    /// Sweep waveform.
    pub shape: LfoShape,
}

/// Map the manual knob to the signed base delay in ms.
#[inline]
pub fn manual_to_ms(manual: f32) -> f32 {
    lerp(MANUAL_MIN_MS, MANUAL_MAX_MS, manual.clamp(0.0, 1.0))
}

/// Process one sample. `side` is -1.0 for the left channel and +1.0 for the
/// right channel (used to flip the LFO phase offset).
pub fn process(input: f32, state: &mut State, side: f32, params: &Params, sample_rate: f32) -> f32 {
    let sr = sample_rate.max(1.0);

    // Per-channel LFO phase offset (delta-shift like the other modulation stages).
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
            shape: params.shape,
            free_run: true,
            smooth_time_s: 0.08,
        },
        sr,
    );

    let offset = (manual_to_ms(params.manual) + 10.0 * lfo * params.depth.clamp(0.0, 1.0))
        .clamp(MANUAL_MIN_MS, MANUAL_MAX_MS);
    let head = state.write_idx as f32;
    state.reference[state.write_idx] = input;
    state.buffer[state.write_idx] = input + params.regen.clamp(0.0, 0.9) * state.fb_tap;
    state.dry = read_ring(&state.reference, head - 0.010 * sr);
    let delayed = read_ring(&state.buffer, head - (10.0 + offset) * sr / 1000.0);

    // Tone: darken the wet path (LP toward the low end of the tone knob).
    let cutoff_hz = 250.0 + params.tone * 16_500.0;
    state.wet_filter = one_pole_lp(delayed, state.wet_filter, cutoff_hz, sr);
    let wet = state.wet_filter;
    state.write_idx = (state.write_idx + 1) & (state.buffer.len() - 1);
    state.fb_tap = wet;

    // Dry/wet crossfade (notch comb forms in the middle).
    state.dry * (1.0 - params.mix.clamp(0.0, 1.0)) + wet * params.mix.clamp(0.0, 1.0)
}

#[test]
fn crossing_is_continuous() {
    let mut state = State::default();
    for i in 0..2000 {
        let p = Params {
            manual: if i < 1000 { 0.3999 } else { 0.4001 },
            depth: 0.0,
            rate_hz: 0.0,
            regen: 0.0,
            mix: 1.0,
            tone: 1.0,
            width: 0.0,
            shape: LfoShape::Sine,
        };
        let y = process(0.5, &mut state, 1.0, &p, 48000.0);
        if i > 900 {
            assert!((y - 0.5).abs() < 1e-5);
        }
    }
}
