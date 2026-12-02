//! Vintage delay vibrato stage.
//!
//! A short delay whose read position is swept by an LFO; because the pitch
//! shift of a modulated delay is the *derivative* of the delay time, a slow
//! sine sweep produces the classic smooth "warbling" vibrato (Boss VB-2
//! school). The depth of the sweep is gated by an envelope follower with a
//! long attack — the signature **rise** control: when you pick hard, the
//! vibrato swells in over a user-set time instead of wobbling constantly.
//!
//! The base delay keeps the read well away from 0 so the interpolation never
//! clicks; a warm one-pole LP on the wet path adds the tape-y coloration.

use pedal_shared::{
    lerp, lfo_process, one_pole_lp, rate_samples_pow2, read_ring, EnvelopeFollower, LfoParams,
    LfoShape, LfoState,
};

/// Power-of-two ring buffer: ~85 ms at 48 kHz (vibrato only needs ~15 ms).
pub const MAX_DELAY_SAMPLES: usize = 4096;

/// Base delay (ms) the LFO swings around; keeps reads > 0.
pub const BASE_DELAY_MS: f32 = 4.0;

pub const DEFAULT_RISE: f32 = 0.3;
pub const DEFAULT_FALL: f32 = 0.5;

/// Per-channel vibrato state.
#[derive(Clone)]
pub struct State {
    /// Delay ring buffer (allocated once; never on the audio thread).
    pub buffer: Vec<f32>,
    pub write_idx: usize,
    pub lfo: LfoState,
    /// LFO phase offset currently applied to this channel (radians).
    pub applied_phase_offset: f32,
    /// Envelope follower gating the depth (the "rise swell").
    pub swell: EnvelopeFollower,
    /// Sample rate the follower was last configured for.
    last_sample_rate: f32,
    /// Last rise/fall values so `set_times` only runs when the knobs move.
    last_rise_ms: f32,
    last_fall_ms: f32,
    /// Tone-filter state on the wet path.
    pub wet_filter: f32,
}

impl State {
    /// State for `sample_rate`; the vibrato line is a duration, so it grows
    /// with the rate.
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
            swell: EnvelopeFollower::default(),
            last_sample_rate: 0.0,
            last_rise_ms: 0.0,
            last_fall_ms: 0.0,
            wet_filter: 0.0,
        }
    }
}

/// Immutable per-sample parameters.
pub struct Params {
    /// Peak swing of the delay modulation in ms.
    pub depth_ms: f32,
    /// LFO rate in Hz.
    pub rate_hz: f32,
    /// Swell attack (rise) in ms.
    pub rise_ms: f32,
    /// Swell release (fall) in ms.
    pub fall_ms: f32,
    /// LFO phase offset between channels in radians (0..PI).
    pub width: f32,
    /// Wet-path low-pass tone 0..1 (1 = bright).
    pub tone: f32,
    /// LFO waveform.
    pub shape: LfoShape,
    /// Dry/wet blend 0..1 (1 = pure vibrato).
    pub mix: f32,
}

/// Map rise (0..1) to ms (0.05 s..6 s).
pub fn rise_to_ms(rise: f32) -> f32 {
    lerp(50.0, 6000.0, rise.clamp(0.0, 1.0))
}

/// Map fall (0..1) to ms (0.05 s..2 s).
pub fn fall_to_ms(fall: f32) -> f32 {
    lerp(50.0, 2000.0, fall.clamp(0.0, 1.0))
}

/// Process one sample. `side` is -1.0 for the left channel and +1.0 for the
/// right channel (used to flip the LFO phase offset).
pub fn process(input: f32, state: &mut State, side: f32, params: &Params, sample_rate: f32) -> f32 {
    let sr = sample_rate.max(1.0);

    // Keep the swell follower's time constants aligned with the host rate.
    if (sr - state.last_sample_rate).abs() > 0.5 {
        state.swell.set_sample_rate(sr);
        state.last_sample_rate = sr;
    }
    if (params.rise_ms - state.last_rise_ms).abs() > 1.0
        || (params.fall_ms - state.last_fall_ms).abs() > 1.0
    {
        state.swell.set_times(params.rise_ms, params.fall_ms);
        state.last_rise_ms = params.rise_ms;
        state.last_fall_ms = params.fall_ms;
    }

    // Per-channel LFO phase offset.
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
            smooth_time_s: 0.05,
        },
        sr,
    );

    // Swell: depth multiplies by the envelope so vibrato only exists while
    // the note rings, rising in slowly (the VB-2 trick).
    let swell = state.swell.process(input.abs());

    // Delay time: base + LFO swing scaled by depth * swell.
    let lfo01 = lfo * 0.5 + 0.5; // 0..1
    let swing = params.depth_ms.clamp(0.0, 8.0) * swell;
    let delay_ms = BASE_DELAY_MS.max(0.5) + swing * lfo01 * 2.0;
    let delay_samples = delay_ms * sr / 1000.0;

    let read_pos = state.write_idx as f32 - delay_samples;
    let delayed = read_ring(&state.buffer, read_pos);

    // Warm wet coloration.
    let cutoff_hz = 300.0 + params.tone * 14_000.0;
    state.wet_filter = one_pole_lp(delayed, state.wet_filter, cutoff_hz, sr);
    let wet = state.wet_filter;

    state.buffer[state.write_idx] = input;
    state.write_idx = (state.write_idx + 1) & (state.buffer.len() - 1);

    // Wet-only vibrato by default (mix blends dry back in for a chorus-like
    // in-between sound).
    wet * params.mix.clamp(0.0, 1.0) + input * (1.0 - params.mix.clamp(0.0, 1.0))
}
