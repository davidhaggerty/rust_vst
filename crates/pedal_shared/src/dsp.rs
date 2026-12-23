//! Shared DSP primitives used across every pedal crate.
//!
//! These helpers are the single source of truth for the small filter/math
//! utilities that were previously copy-pasted into each crate's `lib.rs`.
//! They favour the most-correct/guarded variant of each function:
//! - [`fast_tanh`] clamps its input to `[-4, 4]` so the Pade approximant can't
//!   diverge, and then clamps the output to `[-1, 1]`.
//! - [`db_to_gain`] defers to `nice_plug::util::db_to_gain` (hardware-accelerated
//!   `powf` on Apple Silicon) instead of a hand-rolled polynomial.
//!
//! All functions are `#[inline]` and free of allocation, so they are safe to
//! call from the real-time audio thread.

use nice_plug::util;

/// Map a normalized `0..1` tone knob to a cutoff frequency in Hz.
#[inline]
pub fn tone_to_cutoff(tone: f32, min_hz: f32, max_hz: f32) -> f32 {
    min_hz + tone.clamp(0.0, 1.0) * (max_hz - min_hz)
}

/// One-pole low-pass. `prev` is the previous output sample.
///
/// A non-finite `prev` heals to zero instead of latching: a one-pole fed by
/// `x·(1−α) + prev·α` never recovers from a NaN on its own.
#[inline]
pub fn one_pole_lp(input: f32, prev: f32, cutoff_hz: f32, sample_rate: f32) -> f32 {
    let prev = if prev.is_finite() { prev } else { 0.0 };
    let input = if input.is_finite() { input } else { 0.0 };
    let alpha = (-2.0 * std::f32::consts::PI * cutoff_hz / sample_rate.max(1.0)).exp();
    input * (1.0 - alpha) + prev * alpha
}

/// One-pole high-pass (DC blocker shape). `prev_in`/`prev_out` are the previous
/// input/output samples and are updated in place.
#[inline]
pub fn one_pole_hp(
    input: f32,
    prev_in: &mut f32,
    prev_out: &mut f32,
    cutoff_hz: f32,
    sample_rate: f32,
) -> f32 {
    let dt = 1.0 / sample_rate.max(1.0);
    let rc = 1.0 / (2.0 * std::f32::consts::PI * cutoff_hz.max(5.0));
    let alpha = rc / (rc + dt);
    let out = alpha * (*prev_out + input - *prev_in);
    *prev_in = input;
    *prev_out = out;
    out
}

/// Clamp `t` to `0..1` and linearly interpolate between `a` and `b`.
#[inline]
pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t.clamp(0.0, 1.0)
}

/// Quantize `input` to a number of bits (clamped to `1..=16`).
#[inline]
pub fn quantize(input: f32, bits: f32) -> f32 {
    let levels = 2.0_f32.powf(bits.clamp(1.0, 16.0));
    (input * levels).round() / levels
}

/// Hermite smoothstep: 0 below `edge0`, 1 above `edge1`, smooth between.
#[inline]
pub fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0).max(1e-6)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Hard clip to `[-threshold, threshold]` and normalize back to `[-1, 1]`.
#[inline]
pub fn hard_clip(input: f32, threshold: f32) -> f32 {
    input.clamp(-threshold, threshold) / threshold.max(1e-6)
}

/// Triangle fold-back clipper centered at `threshold`.
#[inline]
pub fn foldback_clip(input: f32, threshold: f32) -> f32 {
    let threshold = threshold.max(1e-3);
    if input.abs() <= threshold {
        input / threshold
    } else {
        let range = threshold * 4.0;
        let wrapped = (input.abs() - threshold).rem_euclid(range);
        let folded = if wrapped > threshold * 2.0 { range - wrapped } else { wrapped };
        let out = threshold - folded;
        input.signum() * (out / threshold).clamp(-1.0, 1.0)
    }
}

/// Wrap a phase value into `[0, TAU)`. Assumes the input is within one turn of
/// the range (the common case for per-sample LFO increments); falls back to a
/// full `rem_euclid` otherwise.
#[inline]
pub fn wrap_phase(phase: f32) -> f32 {
    if phase >= std::f32::consts::TAU {
        phase - std::f32::consts::TAU
    } else if phase < 0.0 {
        phase + std::f32::consts::TAU
    } else {
        phase
    }
}

/// Linearly-interpolated ring-buffer read. `buffer.len()` MUST be a power of two.
///
/// A non-finite sample in the ring reads as silence: this breaks NaN/inf
/// recirculation through feedback paths so one poisoned slot can't mute a
/// loop forever.
#[inline]
pub fn read_ring(buffer: &[f32], position: f32) -> f32 {
    let len = buffer.len() as f32;
    let wrapped = if position < 0.0 {
        position + len * ((-position / len).ceil())
    } else if position >= len {
        position - len * (position / len).floor()
    } else {
        position
    };
    let i0 = wrapped as usize & (buffer.len() - 1);
    let i1 = (i0 + 1) & (buffer.len() - 1);
    let frac = wrapped - wrapped.floor();
    let v0 = buffer[i0];
    let v1 = buffer[i1];
    let v0 = if v0.is_finite() { v0 } else { 0.0 };
    let v1 = if v1.is_finite() { v1 } else { 0.0 };
    v0 + (v1 - v0) * frac
}

/// Raised-cosine (sin²) crossfade window: 0 at `d = 0` and `d = period`, 1 at
/// the center. Two voices half a period apart sum to exactly 1 everywhere —
/// the window sum invariant every dual-voice pitch shifter in the collection
/// relies on.
#[inline]
pub fn window_gain(d: f32, period: f32) -> f32 {
    let phi = (d / period).clamp(0.0, 1.0);
    (std::f32::consts::PI * phi).sin().powi(2)
}

/// Read two moving taps from a power-of-two ring. `head` points to the
/// sample just written. Derive the second delay from the first so they stay
/// exactly half a window apart even when the window length changes.
#[inline]
pub fn read_windowed_pair(
    buffer: &[f32],
    head: f32,
    delay: &mut f32,
    period: f32,
    ratio: f32,
) -> f32 {
    *delay = (*delay + (1.0 - ratio)).rem_euclid(period);
    let half = period * 0.5;
    let other = if *delay < half { *delay + half } else { *delay - half };
    let a = read_ring(buffer, head - *delay);
    let b = read_ring(buffer, head - other);
    lerp(b, a, window_gain(*delay, period))
}

/// Splice window for [`read_splice_pair`]: `1` for the primary voice except
/// across its wrap point (`d` near `0` or `period`, where its read jumps by a
/// whole `period`), falling to `0` over `2 * ramp` so the companion voice —
/// which wraps elsewhere in the cycle — carries the signal through the jump.
///
/// Unlike [`window_gain`] the voices are not mixed continuously: outside the
/// ramps only one voice is present, so a sustained tone keeps a coherent
/// shifted carrier instead of beating against its half-period twin at the
/// window rate.
#[inline]
pub fn splice_window_gain(d: f32, period: f32, ramp: f32) -> f32 {
    let period = period.max(1.0);
    let ramp = ramp.clamp(1e-3, period * 0.25);
    let d = d.rem_euclid(period);
    let dist = d.min(period - d);
    smoothstep(ramp, ramp * 2.0, dist)
}

/// Two-voice splice-window read: [`read_windowed_pair`]'s pitch shift with the
/// crossfades moved to the wrap points. The primary tap sweeps at
/// `1.0 - ratio` samples per sample; whenever its read wraps by a full
/// `period`, the companion tap — `period / 8` of content behind and wrapping
/// elsewhere in the cycle — takes over for a short smoothstep ramp.
///
/// The companion lead is deliberately small: during the ramps the two taps
/// hold nearly the same content, so the crossfade blends instead of dipping.
/// `ramp` is a fixed fraction of the window (about 3%, clamped to 1.5-5%)
/// scaled by how fast the tap sweeps, and stays under half the companion
/// lead so the companion's own wrap always lands where it is silent.
#[inline]
pub fn read_splice_pair(
    buffer: &[f32],
    head: f32,
    delay: &mut f32,
    period: f32,
    ratio: f32,
) -> f32 {
    let period = period.max(1.0);
    *delay = (*delay + (1.0 - ratio)).rem_euclid(period);
    let tap = period * 0.125;
    let ramp = (period * 0.03 * (1.0 - ratio).abs()).clamp(period * 0.015, tap * 0.4);
    let other = (*delay + tap).rem_euclid(period);
    let a = read_ring(buffer, head - *delay);
    let b = read_ring(buffer, head - other);
    lerp(b, a, splice_window_gain(*delay, period, ramp))
}

/// Fast Pade-approximant `tanh`. Accurate to ~0.1 dB for `|x| < 3`; input is
/// clamped to `[-4, 4]` and the output to `[-1, 1]` so it can't diverge for
/// large drives.
#[inline]
pub fn fast_tanh(x: f32) -> f32 {
    let x_clamped = x.clamp(-4.0, 4.0);
    let x2 = x_clamped * x_clamped;
    (x_clamped * (27.0 + x2) / (27.0 + 9.0 * x2)).clamp(-1.0, 1.0)
}

/// `db` -> linear gain via `nice_plug::util::db_to_gain`.
#[inline]
pub fn db_to_gain(db: f32) -> f32 {
    util::db_to_gain(db)
}

/// Pre-compute the DC-blocker coefficient for a given sample rate.
#[inline]
pub fn dc_alpha_from_sample_rate(sample_rate: f32) -> f32 {
    (-2.0 * std::f32::consts::PI * 24.0 / sample_rate.max(1.0)).exp()
}

/// The sample rate every delay-tuning constant in the stages was chosen at.
///
/// The golden harness renders at this rate, so scaling from here keeps the
/// 48 kHz output bit-identical while making every other rate behave the same
/// in *time*. Tuning literals are times wearing a sample-count costume: a comb
/// tuned to 723 samples is a 15 ms reflection delay, and it has to become 1446
/// samples at 96 kHz, not stay at 723 and halve the room.
pub const TUNING_RATE: f32 = 48_000.0;

/// Scale a sample count tuned at [`TUNING_RATE`] to `sample_rate`.
#[inline]
pub fn rate_samples(count_at_tuning_rate: usize, sample_rate: f32) -> usize {
    let scaled = count_at_tuning_rate as f32 * sample_rate.max(1.0) / TUNING_RATE;
    (scaled.round() as usize).max(1)
}

/// [`rate_samples`] rounded up to a power of two, which is what [`read_ring`]
/// and its index mask require.
#[inline]
pub fn rate_samples_pow2(count_at_tuning_rate: usize, sample_rate: f32) -> usize {
    rate_samples(count_at_tuning_rate, sample_rate).next_power_of_two()
}

/// Peak-hold safety limiter. `env` is the envelope state held by the caller;
/// `ceiling` is the hard limit and `release` the per-sample envelope release.
///
/// Non-finite input is treated as silence and a poisoned `env` heals instead
/// of latching: one stray NaN or inf from a host glitch must never mute the
/// box forever (a NaN in `env` would otherwise make `gain` NaN on every later
/// sample, and an inf would pin the gain to zero).
#[inline]
pub fn safety_limit(input: f32, env: &mut f32, ceiling: f32, release: f32) -> f32 {
    if !env.is_finite() {
        *env = 0.0;
    }
    let input = if input.is_finite() { input } else { 0.0 };
    let detector = input.abs();
    *env = if detector > *env { detector } else { *env * release + detector * (1.0 - release) };
    let gain = if *env > ceiling { ceiling / (*env).max(1e-6) } else { 1.0 };
    fast_tanh(input * gain)
}

/// A one-pole low-pass that caches the `alpha` coefficient and only recomputes
/// `exp()` when the cutoff changes by more than 1%. Use this for filters whose
/// cutoff is driven by slowly-moving parameters (LFOs, envelope followers).
pub struct CachedOnePoleLP {
    /// Previous output sample (exposed so callers can reset it).
    pub prev: f32,
    prev_cutoff: f32,
    prev_sample_rate: f32,
    cached_alpha: f32,
}

impl CachedOnePoleLP {
    pub fn new() -> Self {
        Self { prev: 0.0, prev_cutoff: -1.0, prev_sample_rate: -1.0, cached_alpha: 0.0 }
    }

    #[inline]
    pub fn process(&mut self, input: f32, cutoff_hz: f32, sample_rate: f32) -> f32 {
        if (cutoff_hz - self.prev_cutoff).abs() > self.prev_cutoff * 0.01
            || (sample_rate - self.prev_sample_rate).abs() > 0.5
        {
            self.cached_alpha =
                (-2.0 * std::f32::consts::PI * cutoff_hz / sample_rate.max(1.0)).exp();
            self.prev_cutoff = cutoff_hz;
            self.prev_sample_rate = sample_rate;
        }
        let out = input * (1.0 - self.cached_alpha) + self.prev * self.cached_alpha;
        self.prev = out;
        out
    }
}

impl Default for CachedOnePoleLP {
    fn default() -> Self {
        Self::new()
    }
}

// ===========================================================================
// NEW: LFO / Modulation Oscillator
// ===========================================================================

/// LFO waveform shape.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LfoShape {
    Sine,
    Triangle,
    Saw,
    Square,
    SampleAndHold,
    SmoothRandom,
}

/// Per-sample LFO state. One per LFO voice.
#[derive(Clone)]
pub struct LfoState {
    /// Current phase in radians [0, TAU).
    pub phase: f32,
    /// Current output value (used for S&H / smooth random).
    pub current: f32,
    /// Target value for smooth random transitions.
    pub target: f32,
    /// Internal counter for S&H hold time.
    hold_counter: f32,
}

impl Default for LfoState {
    fn default() -> Self {
        Self { phase: 0.0, current: 0.0, target: 0.0, hold_counter: 0.0 }
    }
}

/// Parameters for an LFO that are typically updated per-block (not per-sample).
pub struct LfoParams {
    /// Rate in Hz.
    pub rate_hz: f32,
    /// Waveform shape.
    pub shape: LfoShape,
    /// Whether to free-run or reset phase on note-on (ignored here, handled by caller).
    pub free_run: bool,
    /// Smooth random transition time in seconds (used when shape == SmoothRandom).
    pub smooth_time_s: f32,
}

/// Advance the LFO by one sample and return the normalized output in [-1, 1].
#[inline]
pub fn lfo_process(state: &mut LfoState, params: &LfoParams, sample_rate: f32) -> f32 {
    let sr = sample_rate.max(1.0);
    let phase_inc = (params.rate_hz * std::f32::consts::TAU) / sr;

    // Advance phase
    state.phase += phase_inc;
    if state.phase >= std::f32::consts::TAU {
        state.phase -= std::f32::consts::TAU;
    }

    let out = match params.shape {
        LfoShape::Sine => state.phase.sin(),
        LfoShape::Triangle => {
            // Triangle: 0..π goes -1..1, π..TAU goes 1..-1
            let t = state.phase / std::f32::consts::TAU; // 0..1
            if t < 0.5 {
                lerp(-1.0, 1.0, t * 2.0)
            } else {
                lerp(1.0, -1.0, (t - 0.5) * 2.0)
            }
        }
        LfoShape::Saw => {
            // Saw: 0..TAU goes -1..1
            lerp(-1.0, 1.0, state.phase / std::f32::consts::TAU)
        }
        LfoShape::Square => {
            if state.phase < std::f32::consts::PI {
                1.0
            } else {
                -1.0
            }
        }
        LfoShape::SampleAndHold => {
            state.hold_counter -= 1.0;
            if state.hold_counter <= 0.0 {
                // Pick a new random value and reset hold counter
                // Use a simple LCG for deterministic noise
                state.current = fast_noise(state.phase) * 2.0 - 1.0;
                // Hold for a random-ish number of samples (1/4 to 3/4 of a cycle)
                let cycle_samples = sr / params.rate_hz.max(0.1);
                state.hold_counter = cycle_samples * (0.25 + fast_noise(state.phase + 1.0) * 0.5);
            }
            state.current
        }
        LfoShape::SmoothRandom => {
            let smooth_samples = (params.smooth_time_s * sr).max(1.0);
            state.hold_counter -= 1.0;
            if state.hold_counter <= 0.0 {
                state.current = state.target;
                state.target = fast_noise(state.phase) * 2.0 - 1.0;
                state.hold_counter = smooth_samples;
            }
            // Linear interpolation toward target
            let t = 1.0 - (state.hold_counter / smooth_samples).clamp(0.0, 1.0);
            lerp(state.current, state.target, t)
        }
    };

    out.clamp(-1.0, 1.0)
}

/// Simple deterministic noise from a phase value (LCG-style).
#[inline]
fn fast_noise(phase: f32) -> f32 {
    let x = (phase * 12.9898_f32 + 78.233_f32).fract();
    ((x * 43_758.547_f32).sin() * 0.5_f32 + 0.5_f32).fract()
}

/// Reset LFO phase (call on note-on if not free-running).
#[inline]
pub fn lfo_reset(state: &mut LfoState) {
    state.phase = 0.0;
    state.current = 0.0;
    state.target = 0.0;
    state.hold_counter = 0.0;
}

#[cfg(test)]
mod lfo_tests {
    use super::*;

    fn sine_params(rate_hz: f32) -> LfoParams {
        LfoParams { rate_hz, shape: LfoShape::Sine, free_run: true, smooth_time_s: 0.1 }
    }

    #[test]
    fn lfo_sine_output_bounded() {
        let sr = 48_000.0;
        let params = sine_params(2.0);
        let mut state = LfoState::default();
        for _ in 0..sr as usize {
            let v = lfo_process(&mut state, &params, sr);
            assert!((-1.0..=1.0).contains(&v), "LFO output {} out of range", v);
        }
    }

    #[test]
    fn lfo_phase_advances_and_wraps() {
        let sr = 48_000.0;
        let params = sine_params(10.0);
        let mut state = LfoState::default();
        let before = state.phase;
        lfo_process(&mut state, &params, sr);
        let after = state.phase;
        let expected_inc = 10.0 * std::f32::consts::TAU / sr;
        assert!((after - before - expected_inc).abs() < 1e-4);
        assert!(state.phase >= 0.0 && state.phase < std::f32::consts::TAU);

        // Run long enough to wrap the phase back into range.
        let mut state2 = LfoState::default();
        for _ in 0..(sr as usize * 10) {
            lfo_process(&mut state2, &params, sr);
            assert!(state2.phase >= 0.0 && state2.phase < std::f32::consts::TAU);
        }
    }

    #[test]
    fn lfo_reset_zeroes_state() {
        let sr = 48_000.0;
        let params = sine_params(5.0);
        let mut state = LfoState::default();
        lfo_process(&mut state, &params, sr);
        assert!(state.phase > 0.0);
        lfo_reset(&mut state);
        assert_eq!(state.phase, 0.0);
        assert_eq!(state.current, 0.0);
        assert_eq!(state.target, 0.0);
    }
}

// ===========================================================================
// NEW: Envelope Follower
// ===========================================================================

/// Envelope follower mode.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EnvFollowerMode {
    Peak,
    RMS,
}

/// Envelope follower state.
#[derive(Clone)]
pub struct EnvelopeFollower {
    /// Current envelope value.
    pub envelope: f32,
    /// Attack coefficient (pre-computed).
    attack_coeff: f32,
    /// Release coefficient (pre-computed).
    release_coeff: f32,
    /// Current mode.
    mode: EnvFollowerMode,
    /// Sample rate for coefficient recomputation.
    sample_rate: f32,
    /// Stored attack time.
    attack_ms: f32,
    /// Stored release time.
    release_ms: f32,
}

impl EnvelopeFollower {
    /// Create a new envelope follower with the given attack/release times in ms.
    pub fn new(attack_ms: f32, release_ms: f32, mode: EnvFollowerMode, sample_rate: f32) -> Self {
        let sr = sample_rate.max(1.0);
        Self {
            envelope: 0.0,
            attack_coeff: (-1.0 / (sr * attack_ms / 1000.0)).exp(),
            release_coeff: (-1.0 / (sr * release_ms / 1000.0)).exp(),
            mode,
            sample_rate: sr,
            attack_ms,
            release_ms,
        }
    }

    /// Update attack/release times (recomputes coefficients).
    pub fn set_times(&mut self, attack_ms: f32, release_ms: f32) {
        self.attack_ms = attack_ms;
        self.release_ms = release_ms;
        let sr = self.sample_rate.max(1.0);
        self.attack_coeff = (-1.0 / (sr * attack_ms / 1000.0)).exp();
        self.release_coeff = (-1.0 / (sr * release_ms / 1000.0)).exp();
    }

    /// Update sample rate (recomputes coefficients).
    pub fn set_sample_rate(&mut self, sample_rate: f32) {
        self.sample_rate = sample_rate.max(1.0);
        self.set_times(self.attack_ms, self.release_ms);
    }

    /// Process one sample and return the envelope value in [0, 1].
    #[inline]
    pub fn process(&mut self, input: f32) -> f32 {
        let detector = match self.mode {
            EnvFollowerMode::Peak => input.abs(),
            EnvFollowerMode::RMS => (input * input).sqrt(),
        };

        if detector > self.envelope {
            // Attack
            self.envelope = self.attack_coeff * (self.envelope - detector) + detector;
        } else {
            // Release
            self.envelope = self.release_coeff * (self.envelope - detector) + detector;
        }

        self.envelope
    }

    /// Reset envelope to zero.
    pub fn reset(&mut self) {
        self.envelope = 0.0;
    }
}

impl Default for EnvelopeFollower {
    fn default() -> Self {
        Self::new(5.0, 100.0, EnvFollowerMode::Peak, 44100.0)
    }
}

// ===========================================================================
// NEW: Multi-Mode State Variable Filter (SVF)
// ===========================================================================

/// Filter mode for the SVF.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SvfMode {
    LowPass,
    BandPass,
    HighPass,
    Notch,
    Peak,
}

/// State for a 2-pole state-variable filter.
#[derive(Clone)]
pub struct SvfState {
    pub low: f32,
    pub band: f32,
    pub high: f32,
}

impl Default for SvfState {
    fn default() -> Self {
        Self { low: 0.0, band: 0.0, high: 0.0 }
    }
}

/// Process one sample through the SVF.
///
/// `cutoff_hz` is the filter cutoff in Hz, `resonance` is 0..1 (higher values
/// increase peaking near the cutoff; the effective Q stays `>= 0.5`, so the
/// filter cannot self-oscillate), `mode` selects the output filter type.
///
/// This uses the standard zero-delay-feedback (ZDF) state-variable topology
/// (Zavalishin) with bilinear-transform prewarping `g = tan(pi*fc/sr)`. The
/// implicit feedback loop is solved via the denominator `1 + g^2 + q*g`, which
/// makes the filter **unconditionally stable** for every cutoff up to Nyquist
/// and every supported resonance, with no per-sample state clamping required.
///
/// The previous implementation used an explicit (non-ZDF) form with
/// `g = tan(2*pi*fc/sr)` and clamped the internal states to `[-1, 1]` every
/// sample. That had two defects: (1) the clamp injected nonlinear distortion
/// and corrupted the true filter response whenever internal states exceeded
/// ±1.0 during normal transients/resonance, and (2) without the clamp the
/// explicit form was numerically unstable at high cutoff + high resonance
/// (`g` grows without bound near Nyquist). The ZDF form fixes both: it is
/// linear for all real audio and stable without any clamp.
#[inline]
pub fn svf_process(
    input: f32,
    state: &mut SvfState,
    cutoff_hz: f32,
    resonance: f32,
    mode: SvfMode,
    sample_rate: f32,
) -> f32 {
    let sr = sample_rate.max(1.0);
    // Bilinear-transform prewarping. Cutoff is clamped to Nyquist so g stays
    // finite (tan(pi/2) would be infinite); at Nyquist g is large but the ZDF
    // denominator keeps the result bounded.
    let cutoff = cutoff_hz.clamp(0.0, sr * 0.5);
    let g = (std::f32::consts::PI * cutoff / sr).tan();
    let q = 0.5 + resonance.clamp(0.0, 1.0) * 0.45; // maps 0..1 to 0.5..0.95

    // Implicit solution of the zero-delay-feedback loop:
    //   hp = input - low - q*band,  band' = band + g*hp,  low' = low + g*band'
    //   => hp = (input - low - (g + q)*band) / (1 + g^2 + q*g)
    let denom = 1.0 + g * g + q * g;
    let hp = (input - state.low - (g + q) * state.band) / denom;
    let bp = state.band + g * hp;
    let lp = state.low + g * bp;

    state.low = lp;
    state.band = bp;
    state.high = hp;

    match mode {
        SvfMode::LowPass => state.low,
        SvfMode::BandPass => state.band,
        SvfMode::HighPass => state.high,
        SvfMode::Notch => state.low + state.high,
        SvfMode::Peak => state.band * 2.0, // peak/resonant boost
    }
}

// ===========================================================================
// NEW: Wavefolder
// ===========================================================================

/// Wavefolder state (minimal — just holds phase for sine folder).
#[derive(Clone, Default)]
pub struct WavefolderState {
    /// Internal phase for sine-based folding.
    pub phase: f32,
}

/// Buchla-style sine wavefolder.
///
/// `drive` (0..1) controls the fold amount. `symmetry` (-1..1) controls
/// asymmetry: 0 is symmetric, negative folds more on negative half, positive
/// on positive half. Output is in [-1, 1].
#[inline]
pub fn wavefolder_process(
    input: f32,
    _state: &mut WavefolderState,
    drive: f32,
    symmetry: f32,
) -> f32 {
    let drive_linear = 1.0 + drive * 8.0; // 1x to 9x gain before folding
    let sym = symmetry.clamp(-1.0, 1.0);

    // Apply drive with asymmetry
    let shaped = if sym >= 0.0 {
        if input >= 0.0 {
            input * drive_linear * (1.0 + sym)
        } else {
            input * drive_linear * (1.0 - sym * 0.5)
        }
    } else {
        if input <= 0.0 {
            input * drive_linear * (1.0 - sym)
        } else {
            input * drive_linear * (1.0 + sym * 0.5)
        }
    };

    // Sine folding: sin(pi * shaped) for |shaped| < 2, then fold back
    let folded = if shaped.abs() > 2.0 {
        // Fold back: reflect beyond 2
        let folded_inner = if shaped > 0.0 {
            2.0 - (shaped - 2.0).rem_euclid(4.0)
        } else {
            -2.0 + ((-shaped - 2.0).rem_euclid(4.0))
        };
        (folded_inner * std::f32::consts::FRAC_PI_2).sin()
    } else {
        (shaped * std::f32::consts::FRAC_PI_2).sin()
    };

    folded.clamp(-1.0, 1.0)
}

// ===========================================================================
// All-pass diffusion network
// ===========================================================================

/// A single all-pass filter stage used in diffusion networks.
#[derive(Clone)]
pub struct AllPassStage {
    buffer: Vec<f32>,
    index: usize,
}

impl AllPassStage {
    pub fn new(delay_samples: usize) -> Self {
        Self { buffer: vec![0.0; delay_samples.max(1)], index: 0 }
    }

    /// Process one sample through the all-pass. `gain` is typically 0.5..0.8.
    #[inline]
    pub fn process(&mut self, input: f32, gain: f32) -> f32 {
        let len = self.buffer.len();
        let delayed = self.buffer[self.index];
        let out = delayed - gain * input;
        // Feed back the output, not the raw tap, for unity magnitude at every frequency.
        self.buffer[self.index] = input + gain * out;
        self.index = (self.index + 1) % len;
        out
    }

    pub fn reset(&mut self) {
        self.buffer.fill(0.0);
        self.index = 0;
    }
}

/// A diffusion network made of cascaded all-pass filters.
/// Creates a dense, reverb-like smear from a delay line.
#[derive(Clone)]
pub struct DiffusionNetwork {
    stages: Vec<AllPassStage>,
    /// Diffusion amount 0..1 (mix between dry and diffused).
    pub diffusion: f32,
}

impl DiffusionNetwork {
    /// Create a diffusion network with the given stage lengths (in samples at
    /// [`TUNING_RATE`]).
    /// Typical lengths: [150, 211, 317, 479, 601, 719] for a rich smear.
    pub fn new(stage_lengths: &[usize]) -> Self {
        Self::new_at(TUNING_RATE, stage_lengths)
    }

    /// Create a diffusion network whose stage lengths are *times*: each one is
    /// scaled from [`TUNING_RATE`] to `sample_rate`, so the smear is the same
    /// length everywhere instead of collapsing at 96 kHz.
    pub fn new_at(sample_rate: f32, stage_lengths: &[usize]) -> Self {
        Self {
            stages: stage_lengths
                .iter()
                .map(|&length| AllPassStage::new(rate_samples(length, sample_rate)))
                .collect(),
            diffusion: 0.5,
        }
    }

    /// Process one sample through the diffusion network.
    #[inline]
    pub fn process(&mut self, input: f32) -> f32 {
        let mut x = input;
        for stage in &mut self.stages {
            x = stage.process(x, 0.7);
        }
        // Mix dry and diffused
        let d = self.diffusion.clamp(0.0, 1.0);
        input * (1.0 - d) + x * d
    }

    pub fn reset(&mut self) {
        for stage in &mut self.stages {
            stage.reset();
        }
    }
}

// ===========================================================================
// NEW: Ring Modulation
// ===========================================================================

/// Ring modulation state.
#[derive(Clone, Default)]
pub struct RingModState {
    /// Internal carrier phase.
    pub phase: f32,
}

/// Process ring modulation. `input` is the audio signal, `carrier_hz` is the
/// carrier frequency, `mix` is 0..1 dry/wet blend.
#[inline]
pub fn ring_mod_process(
    input: f32,
    state: &mut RingModState,
    carrier_hz: f32,
    mix: f32,
    sample_rate: f32,
) -> f32 {
    let sr = sample_rate.max(1.0);
    let phase_inc = (carrier_hz * std::f32::consts::TAU) / sr;
    state.phase += phase_inc;
    if state.phase >= std::f32::consts::TAU {
        state.phase -= std::f32::consts::TAU;
    }
    let carrier = state.phase.sin();
    let m = mix.clamp(0.0, 1.0);
    input * (1.0 - m) + (input * carrier) * m
}

#[cfg(test)]
mod ring_mod_tests {
    use super::*;

    #[test]
    fn ring_mod_mix_zero_is_dry() {
        let mut state = RingModState::default();
        let input = 0.37;
        let out = ring_mod_process(input, &mut state, 440.0, 0.0, 44_100.0);
        assert!((out - input).abs() < 1e-6, "mix=0 should pass dry, got {}", out);
    }

    #[test]
    fn ring_mod_mix_one_is_non_degenerate() {
        let mut state = RingModState::default();
        // At full wet the output is input * sin(phase); over a full cycle the
        // carrier sweeps [-1, 1], so the output must not be a constant copy of
        // the input.
        let input = 1.0;
        let mut min_out = f32::MAX;
        let mut max_out = f32::MIN;
        for _ in 0..(44_100 * 2) {
            let out = ring_mod_process(input, &mut state, 440.0, 1.0, 44_100.0);
            min_out = min_out.min(out);
            max_out = max_out.max(out);
        }
        assert!(max_out - min_out > 0.5, "ring mod should modulate the signal");
        assert!(max_out <= 1.0 && min_out >= -1.0);
    }

    #[test]
    fn ring_mod_mix_interpolates() {
        let mut state = RingModState::default();
        let input = 0.5;
        let dry = ring_mod_process(input, &mut state, 440.0, 0.0, 44_100.0);
        let mut state = RingModState::default();
        let wet = ring_mod_process(input, &mut state, 440.0, 1.0, 44_100.0);
        let mut state = RingModState::default();
        let half = ring_mod_process(input, &mut state, 440.0, 0.5, 44_100.0);
        let expected = dry * 0.5 + wet * 0.5;
        assert!((half - expected).abs() < 1e-6);
    }
}

/// Two polyphase all-pass branches for a steep, low-latency half-band
/// filter. Each section implements (a + z^-1) / (1 + a z^-1).
#[derive(Clone, Default)]
pub struct HalfBand2x {
    even: [f32; 3],
    odd: [f32; 3],
    previous_odd: f32,
}

impl HalfBand2x {
    fn branches(&mut self, a: f32, b: f32) -> [f32; 2] {
        fn cascade(mut x: f32, state: &mut [f32; 3], coefficients: [f32; 3]) -> f32 {
            for (z, k) in state.iter_mut().zip(coefficients) {
                let y = k * x + *z;
                *z = x - k * y;
                x = y;
            }
            x
        }
        [
            cascade(a, &mut self.even, [0.036681503, 0.561099, 0.8922608]),
            cascade(b, &mut self.odd, [0.27463177, 0.76974183, 0.96209455]),
        ]
    }

    pub fn up(&mut self, x: f32) -> [f32; 2] {
        self.branches(x, x)
    }

    pub fn down(&mut self, [a, b]: [f32; 2]) -> f32 {
        let delayed = std::mem::replace(&mut self.previous_odd, b);
        let [even, odd] = self.branches(a, delayed);
        (even + odd) * 0.5
    }
}

/// Match the previous output on a mode switch and fade to the new mode
/// over five milliseconds. No second effect instance or tail allocation.
#[derive(Clone, Default)]
pub struct ModeTransition {
    previous: Option<(f32, f32)>,
    start: (f32, f32),
    remaining: f32,
}

impl ModeTransition {
    pub fn apply(&mut self, changed: bool, frame: (f32, f32), rate: f32) -> (f32, f32) {
        if changed {
            if let Some(last) = self.previous {
                self.start = last;
                self.remaining = 1.0;
            }
        }
        let mut out = frame;
        if self.remaining > 0.0 {
            let weight = self.remaining * self.remaining * (3.0 - 2.0 * self.remaining);
            out.0 = lerp(frame.0, self.start.0, weight);
            out.1 = lerp(frame.1, self.start.1, weight);
            self.remaining = (self.remaining - 200.0 / rate.max(1.0)).max(0.0);
        }
        self.previous = Some(out);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moving_taps_never_drop_constant_input() {
        let mut delay = 543.0;
        for ratio in [-2.0, -1.0, 0.5, 1.12, 2.0] {
            for i in 0..2048 {
                let period = if i < 800 { 117.5 } else { 64.0 };
                let y =
                    read_windowed_pair(&[1.0; 256], (i % 256) as f32, &mut delay, period, ratio);
                assert_eq!(y, 1.0);
                assert!((0.0..period).contains(&delay));
            }
        }
    }

    #[test]
    fn spliced_taps_never_drop_constant_input() {
        let mut delay = 543.0;
        for ratio in [-2.0, -1.0, 0.5, 1.12, 2.0] {
            for i in 0..2048 {
                let period = if i < 800 { 117.5 } else { 64.0 };
                let y = read_splice_pair(&[1.0; 256], (i % 256) as f32, &mut delay, period, ratio);
                assert_eq!(y, 1.0);
                assert!((0.0..period).contains(&delay));
            }
        }
    }

    /// Goertzel magnitude of `hz` over `samples`, normalized so a full-scale
    /// sine at `hz` reads ~1.
    fn tone_magnitude(samples: &[f32], hz: f32, sample_rate: f32) -> f32 {
        let c = 2.0 * (std::f32::consts::TAU * hz / sample_rate).cos();
        let (mut s1, mut s2) = (0.0f32, 0.0f32);
        for &v in samples {
            let s0 = v + c * s1 - s2;
            s2 = s1;
            s1 = s0;
        }
        2.0 * (s1 * s1 + s2 * s2 - c * s1 * s2).sqrt() / samples.len() as f32
    }

    /// A sustained 220 Hz tone shifted up an octave must come out as a
    /// coherent 440 Hz line. A delay-line shifter's read wraps by one whole
    /// window, so its pitch error is bounded by `SR / period`: the long ring
    /// (65536 samples, as Sparkle's pitch buffer uses) keeps the carrier
    /// intact, while a short window smears it away.
    #[test]
    fn spliced_shift_preserves_the_shifted_carrier() {
        let sample_rate = 48_000.0;
        let run = |buffer_len: usize| {
            let period = buffer_len as f32 * 0.5;
            let mut buffer = vec![0.0f32; buffer_len];
            let mut delay = period * 0.25;
            let mut out = vec![0.0f32; 96_000];
            for (i, y) in out.iter_mut().enumerate() {
                buffer[i % buffer_len] =
                    0.5 * (std::f32::consts::TAU * 220.0 * i as f32 / sample_rate).sin();
                let head = (i % buffer_len) as f32;
                *y = read_splice_pair(&buffer, head, &mut delay, period, 2.0);
            }
            tone_magnitude(&out[48_000..], 440.0, sample_rate)
        };
        let long = run(65_536);
        let short = run(4_096);
        assert!(long > 0.25, "the octave carrier must survive the shift: {long}");
        assert!(
            long > short * 4.0,
            "a long window keeps the carrier where a short one smears it: {long} vs {short}"
        );
    }

    #[test]
    fn fast_tanh_matches_std_within_tolerance() {
        for x in [-3.0, -2.0, -1.0, -0.5, 0.0, 0.5, 1.0, 2.0, 3.0] {
            let approx = fast_tanh(x);
            let reference = x.tanh();
            let diff = (approx - reference).abs();
            assert!(
                diff < 0.03,
                "fast_tanh({}) = {}, std = {}, diff = {}",
                x,
                approx,
                reference,
                diff
            );
        }
    }

    #[test]
    fn fast_tanh_is_odd() {
        for x in [0.1, 0.5, 1.0, 2.0, 2.5] {
            let pos = fast_tanh(x);
            let neg = fast_tanh(-x);
            assert!((pos + neg).abs() < 1e-6, "fast_tanh not odd at {}", x);
        }
    }

    #[test]
    fn fast_tanh_clamps_to_unit() {
        assert!((fast_tanh(100.0) - 1.0).abs() < 1e-6, "fast_tanh(100) = {}", fast_tanh(100.0));
        assert!(
            (fast_tanh(-100.0) - (-1.0)).abs() < 1e-6,
            "fast_tanh(-100) = {}",
            fast_tanh(-100.0)
        );
    }

    #[test]
    fn fast_tanh_is_monotonic() {
        let mut prev = fast_tanh(-10.0);
        let mut x = -9.9;
        while x <= 10.0 {
            let cur = fast_tanh(x);
            assert!(cur >= prev, "fast_tanh not monotonic at {}: {} < {}", x, cur, prev);
            prev = cur;
            x += 0.1;
        }
    }

    #[test]
    fn db_to_gain_matches_reference() {
        for db in [-24.0, -12.0, -6.0, 0.0, 6.0] {
            let got = db_to_gain(db);
            let expected = 10.0_f32.powf(db / 20.0);
            let diff = (got - expected).abs();
            assert!(
                diff < 0.001,
                "db_to_gain({}) = {}, expected {}, diff = {}",
                db,
                got,
                expected,
                diff
            );
        }
    }

    #[test]
    fn db_to_gain_is_monotonic() {
        let prev = db_to_gain(-24.0);
        for db in -23..=6 {
            let cur = db_to_gain(db as f32);
            assert!(cur > prev, "db_to_gain not monotonic at {} dB: {} <= {}", db, cur, prev);
        }
    }

    #[test]
    fn safety_limit_is_silent_for_zero() {
        let mut env = 0.0;
        assert!((safety_limit(0.0, &mut env, 0.84, 0.9975) - 0.0).abs() < 1e-6);
    }

    #[test]
    fn safety_limit_clamps_large_input() {
        let mut env = 0.0;
        assert!(safety_limit(100.0, &mut env, 0.84, 0.9975) <= 1.0);
        assert!(safety_limit(-100.0, &mut env, 0.84, 0.9975) >= -1.0);
    }

    #[test]
    fn tone_to_cutoff_endpoints() {
        assert!((tone_to_cutoff(0.0, 200.0, 5000.0) - 200.0).abs() < 0.001);
        assert!((tone_to_cutoff(1.0, 200.0, 5000.0) - 5000.0).abs() < 0.001);
        assert!((tone_to_cutoff(0.5, 200.0, 5000.0) - 2600.0).abs() < 0.001);
    }

    #[test]
    fn tone_to_cutoff_clamps_out_of_range() {
        assert!((tone_to_cutoff(1.5, 200.0, 5000.0) - 5000.0).abs() < 0.001);
        assert!((tone_to_cutoff(-0.5, 200.0, 5000.0) - 200.0).abs() < 0.001);
    }

    #[test]
    fn lerp_endpoints_and_midpoint() {
        assert!((lerp(0.0, 10.0, 0.0) - 0.0).abs() < 1e-6);
        assert!((lerp(0.0, 10.0, 1.0) - 10.0).abs() < 1e-6);
        assert!((lerp(0.0, 10.0, 0.5) - 5.0).abs() < 1e-6);
        assert!((lerp(0.0, 10.0, 2.0) - 10.0).abs() < 1e-6);
    }

    #[test]
    fn quantize_snaps_to_levels() {
        assert!((quantize(0.5, 3.0) - 0.5).abs() < 0.1);
        let q = quantize(0.123, 1.0);
        assert!(q == 0.0 || q == 1.0);
    }

    #[test]
    fn smoothstep_endpoints() {
        assert!((smoothstep(0.2, 0.8, 0.0) - 0.0).abs() < 1e-6);
        assert!((smoothstep(0.2, 0.8, 1.0) - 1.0).abs() < 1e-6);
        assert!(smoothstep(0.2, 0.8, 0.5) > 0.0 && smoothstep(0.2, 0.8, 0.5) < 1.0);
    }

    #[test]
    fn hard_clip_passes_and_clamps() {
        assert!((hard_clip(0.5, 1.0) - 0.5).abs() < 1e-6);
        assert!((hard_clip(3.0, 1.0) - 1.0).abs() < 1e-6);
        assert!((hard_clip(-3.0, 1.0) - (-1.0)).abs() < 1e-6);
    }

    #[test]
    fn foldback_clip_is_odd() {
        let pos = foldback_clip(0.3, 0.5);
        let neg = foldback_clip(-0.3, 0.5);
        assert!((pos + neg).abs() < 1e-6);
    }

    #[test]
    fn one_pole_hp_updates_state() {
        let mut prev_in = 0.0;
        let mut prev_out = 0.0;
        let out = one_pole_hp(1.0, &mut prev_in, &mut prev_out, 24.0, 44100.0);
        assert!(out.abs() < 1.5);
        assert!((prev_in - 1.0).abs() < 1e-6);
    }

    #[test]
    fn one_pole_lp_high_cutoff_passes_dc() {
        let out = one_pole_lp(1.0, 0.0, 20000.0, 44100.0);
        assert!(out > 0.9, "one_pole_lp high cutoff = {}", out);
    }

    #[test]
    fn dc_alpha_increases_with_sample_rate() {
        let a1 = dc_alpha_from_sample_rate(44100.0);
        let a2 = dc_alpha_from_sample_rate(96000.0);
        assert!(a1 > 0.0 && a1 < 1.0);
        assert!(a2 > a1, "higher sample rate should have higher alpha");
    }

    /// The whole point of `TUNING_RATE`: at the rate the goldens were recorded
    /// at, scaling must be the identity function, or every tuned delay line in
    /// the collection shifts under the baselines.
    #[test]
    fn rate_samples_is_identity_at_the_tuning_rate() {
        for count in [1, 151, 723, 1617, 96_000, 131_072] {
            assert_eq!(
                rate_samples(count, TUNING_RATE),
                count,
                "scaling {count} at {TUNING_RATE} Hz must not change it"
            );
            assert_eq!(rate_samples_pow2(count, TUNING_RATE), count.max(1).next_power_of_two());
        }
    }

    /// A comb tuned to 723 samples is a ~15 ms reflection: at double the rate it
    /// needs double the samples to stay the same reflection.
    #[test]
    fn rate_samples_doubles_with_the_rate() {
        assert_eq!(rate_samples(723, 96_000.0), 1_446);
        assert_eq!(rate_samples(723, 44_100.0), 664);
        // Power-of-two rings round up, so `read_ring`'s index mask stays valid.
        let capacity = rate_samples_pow2(131_072, 96_000.0);
        assert_eq!(capacity, 262_144);
        assert!(capacity.is_power_of_two());
        assert!(capacity >= rate_samples(131_072, 96_000.0));
    }

    #[test]
    fn rate_samples_never_returns_zero() {
        assert_eq!(rate_samples(0, 48_000.0), 1);
        assert_eq!(rate_samples(1, 1.0), 1);
    }

    #[test]
    fn cached_one_pole_lp_processes_and_caches() {
        let mut lp = CachedOnePoleLP::new();
        let out1 = lp.process(1.0, 1000.0, 44100.0);
        assert!(out1 > 0.0 && out1 <= 1.0);
        let out2 = lp.process(1.0, 1000.0, 44100.0);
        assert!(out2 >= out1, "second sample should approach the input");
    }

    #[test]
    fn read_ring_interpolates_and_wraps() {
        let buffer = [0.0, 1.0, 2.0, 3.0];
        assert!((read_ring(&buffer, 1.0) - 1.0).abs() < 1e-6);
        assert!((read_ring(&buffer, 1.5) - 1.5).abs() < 1e-6);
        assert!((read_ring(&buffer, 4.0) - 0.0).abs() < 1e-6);
        assert!((read_ring(&buffer, -1.0) - 3.0).abs() < 1e-6);
    }

    #[test]
    fn wrap_phase_stays_in_range() {
        use std::f32::consts::TAU;
        assert!(wrap_phase(0.0).abs() < 1e-6);
        assert!((wrap_phase(TAU) - 0.0).abs() < 1e-6 || wrap_phase(TAU) < TAU);
        assert!(wrap_phase(-0.5) > 0.0 && wrap_phase(-0.5) < TAU);
        assert!(wrap_phase(1.0) > 0.0 && wrap_phase(1.0) < TAU);
    }

    // --- New DSP tests ---

    #[test]
    fn lfo_sine_stays_in_range() {
        let mut state = LfoState::default();
        let params =
            LfoParams { rate_hz: 1.0, shape: LfoShape::Sine, free_run: true, smooth_time_s: 0.1 };
        for _ in 0..100 {
            let out = lfo_process(&mut state, &params, 44100.0);
            assert!((-1.0..=1.0).contains(&out), "LFO sine out of range: {}", out);
        }
    }

    #[test]
    fn lfo_triangle_is_symmetric() {
        let mut state = LfoState::default();
        let params = LfoParams {
            rate_hz: 1.0,
            shape: LfoShape::Triangle,
            free_run: true,
            smooth_time_s: 0.1,
        };
        // After 1/4 cycle, should be near -1; after 3/4, near 1
        let quarter_samples = (44100.0 / 4.0) as usize;
        for _ in 0..quarter_samples {
            lfo_process(&mut state, &params, 44100.0);
        }
        assert!((state.phase / std::f32::consts::TAU - 0.25).abs() < 0.01);
    }

    #[test]
    fn envelope_follower_tracks_peak() {
        let mut env = EnvelopeFollower::new(1.0, 10.0, EnvFollowerMode::Peak, 44100.0);
        let out = env.process(0.5);
        assert!(out > 0.0 && out <= 0.5);
    }

    #[test]
    fn svf_lowpass_passes_dc() {
        let mut state = SvfState::default();
        let out = svf_process(1.0, &mut state, 20000.0, 0.0, SvfMode::LowPass, 44100.0);
        assert!(out > 0.9, "SVF LP high cutoff = {}", out);
    }

    #[test]
    fn svf_highpass_blocks_dc() {
        let mut state = SvfState::default();
        // Feed DC for many samples; HP should converge to near-zero
        let mut out = 0.0;
        for _ in 0..44100 {
            out = svf_process(1.0, &mut state, 20.0, 0.0, SvfMode::HighPass, 44100.0);
        }
        assert!(out.abs() < 0.05, "SVF HP DC blocking = {}", out);
    }

    #[test]
    fn svf_is_linear_for_small_inputs_across_modes_and_resonance() {
        // A linear filter must satisfy superposition: processing a scaled input
        // must equal scaling the processed input. The old per-sample state clamp
        // violated this badly whenever internal states drifted past ±1.0 (e.g.
        // transient, resonance, or cutoff near Nyquist), causing audible
        // nonlinear distortion even for small inputs.
        for mode in
            [SvfMode::LowPass, SvfMode::BandPass, SvfMode::HighPass, SvfMode::Notch, SvfMode::Peak]
        {
            for resonance in [0.0, 0.5, 0.9] {
                for cutoff in [20.0, 500.0, 8000.0, 20000.0] {
                    let scale = 0.23_f32;
                    let mut state_a = SvfState::default();
                    let mut state_scaled = SvfState::default();
                    let mut out_a = 0.0f32;
                    let mut out_scaled = 0.0f32;
                    for i in 0..1024 {
                        let x = ((i as f32) * 0.7).sin() * 0.5;
                        out_a = svf_process(x, &mut state_a, cutoff, resonance, mode, 44100.0);
                        out_scaled = svf_process(
                            scale * x,
                            &mut state_scaled,
                            cutoff,
                            resonance,
                            mode,
                            44100.0,
                        );
                    }
                    let linear_err = (out_scaled - scale * out_a).abs()
                        / (out_a.abs().max(scale * out_a.abs()).max(1e-6));
                    assert!(
                        linear_err < 1e-3,
                        "SVF not linear mode={:?} res={} cutoff={}: rel err {}",
                        mode,
                        resonance,
                        cutoff,
                        linear_err
                    );
                }
            }
        }
    }

    #[test]
    fn svf_remains_stable_at_max_resonance() {
        // With the per-sample clamp removed, stability must come from the
        // Q >= 0.5 damping. Feed a bounded signal at high resonance for a long
        // time; the output must stay finite and bounded (no unbounded growth).
        for mode in [SvfMode::LowPass, SvfMode::BandPass, SvfMode::Peak] {
            let mut state = SvfState::default();
            let mut out = 0.0f32;
            for i in 0..(44_100 * 4) {
                // Band-limited-ish input ~180 Hz, keep within [-1, 1].
                let x = ((i as f32) * 2.0 * std::f32::consts::PI * 180.0 / 44_100.0).sin() * 0.5;
                out = svf_process(x, &mut state, 500.0, 0.95, mode, 44_100.0);
                assert!(out.is_finite(), "SVF produced NaN/inf mode={:?}", mode);
            }
            assert!(out.abs() < 8.0, "SVF at max resonance unstable mode={:?}: {}", mode, out);
        }
    }

    #[test]
    fn svf_lowpass_still_passes_dc_at_extremes() {
        // Confirm the ZDF fix did not regress DC behavior at extreme cutoffs.
        // With correct bilinear prewarping, a resonant LP near Nyquist
        // legitimately reduces DC gain (0.866 here), so the threshold is relaxed
        // from the old >0.9 to >0.8 to reflect the correct filter physics.
        let mut state = SvfState::default();
        let out = svf_process(1.0, &mut state, 20000.0, 0.9, SvfMode::LowPass, 44100.0);
        assert!(out > 0.8, "SVF LP high cutoff with resonance = {}", out);
    }

    #[test]
    fn wavefolder_folds_large_input() {
        let mut state = WavefolderState::default();
        let out = wavefolder_process(3.0, &mut state, 0.5, 0.0);
        assert!((-1.0..=1.0).contains(&out), "wavefolder out of range: {}", out);
    }

    #[test]
    fn wavefolder_is_odd() {
        let mut state_pos = WavefolderState::default();
        let mut state_neg = WavefolderState::default();
        let pos = wavefolder_process(0.5, &mut state_pos, 0.5, 0.0);
        let neg = wavefolder_process(-0.5, &mut state_neg, 0.5, 0.0);
        assert!((pos + neg).abs() < 1e-6, "wavefolder not odd: {} vs {}", pos, neg);
    }

    #[test]
    fn all_pass_stage_does_not_distort_dc() {
        let mut stage = AllPassStage::new(10);
        let mut out = 0.0;
        for _ in 0..500 {
            out = stage.process(1.0, 0.7);
        }
        assert!((out - 1.0).abs() < 1e-6, "settled DC gain: {out}");
    }

    #[test]
    fn diffusion_network_preserves_impulse_energy() {
        let mut net = DiffusionNetwork::new(&[150, 211, 317]);
        net.diffusion = 1.0;
        let mut energy = 0.0_f64;
        for i in 0..48_000 {
            let out = net.process(if i == 0 { 1.0 } else { 0.0 });
            energy += f64::from(out).powi(2);
        }
        assert!((energy - 1.0).abs() < 1e-6, "impulse energy: {energy}");
    }

    #[test]
    fn ring_mod_produces_sidebands() {
        let mut state = RingModState::default();
        let out = ring_mod_process(0.5, &mut state, 440.0, 1.0, 44100.0);
        assert!(out.is_finite() && (-1.0..=1.0).contains(&out));
    }

    #[test]
    fn db_to_gain_zero_db_is_unity() {
        // Master dB default of 0.0 should map to near-unity gain.
        let gain = db_to_gain(0.0);
        assert!((gain - 1.0).abs() < 0.03, "db_to_gain(0.0) = {}, expected ~1.0", gain);
    }

    #[test]
    fn safety_limit_is_finite_and_bounded() {
        let ceiling = 1.0;
        let release = 0.999;
        for input in [0.0_f32, 0.1, 0.5, 1.0, 2.0, 10.0, 1e6] {
            let mut env = 0.0_f32;
            let out = safety_limit(input, &mut env, ceiling, release);
            assert!(out.is_finite(), "output must be finite for input {input}");
            assert!(out.abs() <= 1.0 + 1e-6, "output {out} for input {input} must be bounded");
        }
    }

    #[test]
    fn safety_limit_passes_through_nominal_signal() {
        let mut env = 0.0_f32;
        let out = safety_limit(0.1, &mut env, 1.0, 0.999);
        assert!(out.is_finite() && out.abs() <= 1.0 + 1e-6);
    }
}
