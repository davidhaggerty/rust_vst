//! Freeverb-style algorithmic reverb stage (Schroeder topology).
//!
//! Eight parallel comb filters (prime-ish lengths, detuned between channels
//! for stereo width) feed four series allpass filters; the classic trick that
//! turns a sparse comb into a dense, smooth echo tail. On top:
//!
//! - **Pre-delay** separates the dry attack from the tail.
//! - **Damping** (one-pole LP inside every comb loop) darkens the tail over
//!   time — this is the reverb's "tone".
//! - **Shimmer** slowly modulates the effective comb read lengths so the tail
//!   gently breathes instead of sitting static.
//!
//! All buffers are allocated once in `Default` (fixed capacity); the *active*
//! length of each line scales with the `size` knob via modular arithmetic, so
//! the audio thread never allocates or reallocates.

use pedal_shared::{
    lerp, lfo_process, rate_samples, rate_samples_pow2, read_ring, LfoParams, LfoShape, LfoState,
    TUNING_RATE,
};

pub const NUM_COMBS: usize = 8;
pub const NUM_ALLPASS: usize = 4;

/// The largest `size` setting scales every line by this much, so the rings are
/// allocated with that headroom.
const MAX_SIZE_SCALE: f32 = 1.35;
/// Pre-delay ring capacity at [`TUNING_RATE`], scaled with
/// [`rate_samples_pow2`] (the ring mask needs a power of two).
pub const PREDELAY_CAP: usize = 8192;

/// Comb tunings in samples (freeverb lineage). Left channel primes.
const COMB_TUNING_L: [usize; NUM_COMBS] = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
/// Right channel slightly detuned so L/R never line up perfectly.
const COMB_TUNING_R: [usize; NUM_COMBS] =
    [1116 + 23, 1188 + 19, 1277 + 17, 1356 + 13, 1422 + 11, 1491 + 7, 1557 + 5, 1617 + 3];
const ALLPASS_TUNING: [usize; NUM_ALLPASS] = [556, 441, 341, 225];

pub const DEFAULT_PREDELAY_MS: f32 = 20.0;
pub const DEFAULT_MIX: f32 = 0.35;
pub const DEFAULT_SIZE: f32 = 0.6;
pub const DEFAULT_WIDTH: f32 = 0.6;
pub const DEFAULT_SHIMMER: f32 = 0.15;

/// One comb line: storage, write index, and its damping state.
#[derive(Clone)]
pub(crate) struct CombLine {
    buf: Vec<f32>,
    idx: usize,
    damp: f32,
    /// This line's length at the tuning rate, before the size knob scales it.
    tuning: usize,
}

impl CombLine {
    fn new(tuning: usize) -> Self {
        let cap = (tuning as f32 * MAX_SIZE_SCALE).ceil() as usize;
        Self { buf: vec![0.0; cap.max(8)], idx: 0, damp: 0.0, tuning }
    }
}

/// One allpass line.
#[derive(Clone)]
pub(crate) struct AllpassLine {
    buf: Vec<f32>,
    idx: usize,
    /// This line's length at the tuning rate, before the size knob scales it.
    tuning: usize,
}

impl AllpassLine {
    fn new(tuning: usize) -> Self {
        let cap = (tuning as f32 * MAX_SIZE_SCALE).ceil() as usize;
        Self { buf: vec![0.0; cap.max(16)], idx: 0, tuning }
    }
}

/// Per-channel reverb state.
#[derive(Clone)]
pub struct State {
    pub combs: Vec<CombLine>,
    pub allpasses: Vec<AllpassLine>,
    /// Pre-delay ring (power of two).
    pub predelay: Vec<f32>,
    pub pre_idx: usize,
    pub lfo: LfoState,
    /// LFO phase offset currently applied to this channel (radians).
    pub applied_phase_offset: f32,
}

impl State {
    /// Hall state for `sample_rate` on one channel (`side` is -1.0 left, +1.0
    /// right, selecting the detuned tuning set). The tunings are times, so a
    /// 96 kHz host gets twice the samples per line rather than a hall half the
    /// size.
    pub fn new(sample_rate: f32, side: f32) -> Self {
        let sr = sample_rate.max(1.0);
        let tuning = if side < 0.0 { &COMB_TUNING_L } else { &COMB_TUNING_R };
        Self {
            combs: tuning.iter().map(|&t| CombLine::new(rate_samples(t, sr))).collect(),
            allpasses: ALLPASS_TUNING
                .iter()
                .map(|&t| AllpassLine::new(rate_samples(t, sr)))
                .collect(),
            predelay: vec![0.0; rate_samples_pow2(PREDELAY_CAP, sr)],
            pre_idx: 0,
            lfo: LfoState::default(),
            applied_phase_offset: 0.0,
        }
    }
}

impl Default for State {
    fn default() -> Self {
        Self::new(TUNING_RATE, -1.0)
    }
}

/// Immutable per-sample parameters.
pub struct Params {
    /// Room size 0..1 (scales every delay line length).
    pub size: f32,
    /// Comb feedback 0..0.98 (tail length).
    pub decay: f32,
    /// Damping 0..1 (higher = darker tail).
    pub damp: f32,
    /// Pre-delay in ms.
    pub pre_delay_ms: f32,
    /// Dry/wet blend 0..1.
    pub mix: f32,
    /// Stereo width 0..1 (LFO phase offset between channels).
    pub width: f32,
    /// Shimmer 0..1 (LFO modulation amount on the comb reads).
    pub shimmer: f32,
}

/// Process one sample. `side` is -1.0 for the left channel and +1.0 for the
/// right channel (selects the comb tuning set and flips the LFO phase offset).
pub fn process(input: f32, state: &mut State, side: f32, params: &Params, sample_rate: f32) -> f32 {
    let sr = sample_rate.max(1.0);
    let scale = lerp(0.55, 1.35, params.size.clamp(0.0, 1.0));
    let fb = params.decay.clamp(0.0, 0.98);
    let damp = params.damp.clamp(0.0, 0.99);
    let shimmer = params.shimmer.clamp(0.0, 1.0);

    // Slow shimmer LFO with per-channel phase offset.
    let target_offset = side * params.width * 0.5;
    let delta = target_offset - state.applied_phase_offset;
    if delta != 0.0 {
        state.lfo.phase = (state.lfo.phase + delta).rem_euclid(std::f32::consts::TAU);
        state.applied_phase_offset = target_offset;
    }
    let lfo = lfo_process(
        &mut state.lfo,
        &LfoParams { rate_hz: 0.35, shape: LfoShape::Sine, free_run: true, smooth_time_s: 0.1 },
        sr,
    );

    // Pre-delay: write the dry input, read the tail input after `ms`.
    let pre_samples =
        (params.pre_delay_ms * sr / 1000.0).clamp(0.0, state.predelay.len() as f32 * 0.5);
    state.predelay[state.pre_idx] = input;
    let input = read_ring(&state.predelay, state.pre_idx as f32 - pre_samples);
    state.pre_idx = (state.pre_idx + 1) & (state.predelay.len() - 1);

    // Parallel combs.
    let mut acc = 0.0;
    for line in state.combs.iter_mut() {
        let len = ((line.tuning as f32) * scale).max(8.0) as usize;

        // Modulated fractional read position (shimmer) within the active line.
        let len_eff = len as f32 * (1.0 + shimmer * lfo * 0.015);
        let pos = (line.idx as f32 - len_eff).rem_euclid(len as f32);
        let i0 = pos.floor() as usize % len;
        let i1 = (i0 + 1) % len;
        let frac = pos - pos.floor();
        let y = line.buf[i0] * (1.0 - frac) + line.buf[i1] * frac;

        // Damping inside the feedback loop.
        line.damp = y * (1.0 - damp) + line.damp * damp;
        line.buf[line.idx] = input + line.damp * fb;
        line.idx = (line.idx + 1) % len;
        acc += y;
    }

    // Series allpasses to thicken the tail.
    let mut v = acc * 0.25;
    for line in state.allpasses.iter_mut() {
        let len = ((line.tuning as f32) * scale).max(16.0) as usize;
        let y = line.buf[line.idx];
        let bufout = -v + y;
        line.buf[line.idx] = v + y * 0.5;
        line.idx = (line.idx + 1) % len;
        v = bufout;
    }

    // Dry/wet crossfade.
    input * (1.0 - params.mix.clamp(0.0, 1.0)) + v * params.mix.clamp(0.0, 1.0)
}
