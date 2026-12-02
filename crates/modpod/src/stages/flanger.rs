//! Tape-style flanger stage.
//!
//! A short (0.05..15 ms) interpolated delay is swept by an LFO, and the
//! delayed signal is summed against the dry signal to produce the moving comb
//! of notches. Two tricks make it feel like a real tape flange:
//!
//! - **Through-zero**: the `manual` position maps to a *signed* delay time in
//!   [-10, +15] ms; when the delay time crosses below 0 the wet signal is
//!   polarity-flipped, so the notches turn into peaks and back — the classic
//!   "jet plane" dive.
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

/// Signed base delay time in ms (negative => polarity-flipped wet).
pub const MANUAL_MIN_MS: f32 = -10.0;
pub const MANUAL_MAX_MS: f32 = 15.0;

/// Per-channel flanger state.
#[derive(Clone)]
pub struct State {
    /// Delay ring buffer (allocated once; never on the audio thread).
    pub buffer: Vec<f32>,
    pub write_idx: usize,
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
            ..Self::default()
        }
    }
}

impl Default for State {
    fn default() -> Self {
        Self {
            buffer: vec![0.0; MAX_DELAY_SAMPLES],
            write_idx: 0,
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
    /// LFO depth 0..1 (octaves the delay time travels).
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

    // Signed delay: the sign survives the octave sweep so the polarity flip
    // happens exactly when the delay crosses zero (through-zero flanging).
    let base_ms = manual_to_ms(params.manual);
    let ms = base_ms * 2.0_f32.powf(lfo * params.depth.clamp(0.0, 1.0));
    let ms_abs = ms.abs().clamp(0.05, 15.0);
    let inverted = ms < 0.0;

    let delay_samples = ms_abs * sr / 1000.0;
    let read_pos = state.write_idx as f32 - delay_samples;
    let delayed = read_ring(&state.buffer, read_pos);

    // Tone: darken the wet path (LP toward the low end of the tone knob).
    let cutoff_hz = 250.0 + params.tone * 16_500.0;
    state.wet_filter = one_pole_lp(delayed, state.wet_filter, cutoff_hz, sr);
    let wet = if inverted { -state.wet_filter } else { state.wet_filter };

    // Write with regen feedback tap (from the previous sample's wet signal).
    state.buffer[state.write_idx] = input + params.regen.clamp(0.0, 0.9) * state.fb_tap;
    state.write_idx = (state.write_idx + 1) & (state.buffer.len() - 1);
    state.fb_tap = wet;

    // Dry/wet crossfade (notch comb forms in the middle).
    input * (1.0 - params.mix.clamp(0.0, 1.0)) + wet * params.mix.clamp(0.0, 1.0)
}
