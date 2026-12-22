//! Sparkle echo stage.
//!
//! A feedback delay whose repeats turn into crystalline glitter. The delay
//! line repeats the clean, tone-filtered echo; the wet output blends that echo
//! with its pitch-shifted copy — *up either one or two octaves*, two parallel
//! splice-windowed resamplers fed by one pitch ring. A slow LFO sweeps the
//! mixture between the octave and the double octave while every twinkle grain
//! picks its own random blend of the two, so the shimmer sparkles between them
//! and lands on all the mixtures in between. `sparkle` blends the full-band
//! shifted voice into the echo; a ring-modulated, high-passed, grain-gated
//! copy of the same voice sits on top as the airy twinkle layer.

use pedal_shared::{
    lerp, one_pole_hp, one_pole_lp, rate_samples_pow2, read_ring, read_splice_pair, wrap_phase,
};

/// Delay ring, power of two (~3 s at 44.1 kHz).
pub const BUFFER_SIZE: usize = 131_072;

/// Octave + two-octave resampler ring (the glitter path) — a duration, so the
/// crossfade window is the same length in time at every host rate. Long enough
/// that the wrap point's phase jump is tiny (`SR / period` ≤ 1.5 Hz at 48 kHz),
/// so the shifted carrier stays in tune instead of smearing into a comb.
pub const SPARKLE_BUFFER: usize = 65_536;

pub const DEFAULT_SPARKLE: f32 = 0.55;
pub const DEFAULT_TONE: f32 = 0.5;

/// Fixed seed for `State::new`. Non-zero: xorshift32 never leaves zero.
const DEFAULT_SEED: u32 = 0x5EED_1234;
/// Fixed ring-mod carrier — sidebands sit in the crystalline air band.
const RING_HZ: f32 = 3_200.0;
/// Pitch-shift ratios of the two glitter voices: one octave and two octaves up.
const OCTAVE_RATIO: f32 = 2.0;
const TWO_OCTAVE_RATIO: f32 = 4.0;
/// Slow LFO rate sweeping the mixture between the two octave voices (Hz).
const OCTAVE_MIX_HZ: f32 = 0.17;
/// High-pass after the ring mod; keeps low mids out of the glitter path.
const SPARKLE_HP_HZ: f32 = 1_600.0;
/// Slow shimmer LFO rate and the fractional detune it puts on the ratio.
const DETUNE_HZ: f32 = 0.35;
const DETUNE_DEPTH: f32 = 0.004;
/// One-pole time constant for a grain's random octave mixture (seconds).
const GRAIN_MIX_S: f32 = 0.025;
/// Twinkle grain length bounds (ms).
const GRAIN_MIN_MS: f32 = 8.0;
const GRAIN_MAX_MS: f32 = 20.0;
/// One-pole attack/release time constants for the grain envelope (seconds).
const GRAIN_ATTACK_S: f32 = 0.0012;
const GRAIN_RELEASE_S: f32 = 0.006;

/// Per-channel state.
#[derive(Clone)]
pub struct State {
    pub buffer: Vec<f32>,
    pub write_idx: usize,
    /// Octave / two-octave resampler ring (the glitter path).
    pub pitch_buffer: Vec<f32>,
    pub pitch_write_idx: usize,
    /// Voice offsets (samples, in `[0, period)`), one per pitch shifter (the
    /// octave voice and the two-octave voice). Each pair stays exactly half a
    /// period apart so the windows always sum to 1.
    pub d0: f32,
    pub d1: f32,
    /// Ring-mod carrier phase, radians.
    pub ring_phase: f32,
    /// Slow detune LFO phase, radians.
    pub lfo_phase: f32,
    /// Slow octave-mixture LFO phase, radians.
    pub octave_phase: f32,
    /// High-pass filter state.
    pub hp_prev_in: f32,
    pub hp_prev_out: f32,
    /// Tone low-pass state (shared feedback-path tone).
    pub lp_state: f32,
    /// Last wet tap: the clean echo fed into the feedback path.
    pub fb_tap: f32,
    /// Grain PRNG state (xorshift32).
    pub rng: u32,
    /// Seed restored by `clear()`.
    pub seed: u32,
    /// Samples until the next grain is rolled.
    pub grain_timer: u32,
    /// Target gain of the current grain (0 = silent).
    pub grain_target: f32,
    /// Smoothed grain gate envelope.
    pub grain_env: f32,
    /// This grain's random mixture of the octave / two-octave voices (0..1).
    pub grain_mix_target: f32,
    pub grain_mix: f32,
}

impl State {
    /// State for `sample_rate`. Every ring is a duration, so it grows with the
    /// rate; the default seed keeps the glitter deterministic.
    pub fn new(sample_rate: f32) -> Self {
        Self::new_seeded(sample_rate, DEFAULT_SEED)
    }

    /// Like [`State::new`] but with a caller-chosen PRNG seed, so the box can
    /// give each stereo channel its own deterministic glitter.
    pub fn new_seeded(sample_rate: f32, seed: u32) -> Self {
        let buffer = vec![0.0; rate_samples_pow2(BUFFER_SIZE, sample_rate)];
        let pitch_buffer = vec![0.0; rate_samples_pow2(SPARKLE_BUFFER, sample_rate)];
        let period = pitch_buffer.len() as f32 * 0.5;
        let seed = if seed == 0 { DEFAULT_SEED } else { seed };
        Self {
            buffer,
            write_idx: 0,
            pitch_buffer,
            pitch_write_idx: 0,
            d0: period * 0.25,
            d1: period * 0.125,
            ring_phase: 0.0,
            lfo_phase: 0.0,
            octave_phase: 0.0,
            hp_prev_in: 0.0,
            hp_prev_out: 0.0,
            lp_state: 0.0,
            fb_tap: 0.0,
            rng: seed,
            seed,
            grain_timer: 0,
            grain_target: 0.0,
            grain_env: 0.0,
            grain_mix_target: 0.0,
            grain_mix: 0.0,
        }
    }

    /// Reset every buffer, filter, oscillator and PRNG/gate value to the
    /// freshly-built state.
    pub fn clear(&mut self) {
        self.buffer.fill(0.0);
        self.write_idx = 0;
        self.pitch_buffer.fill(0.0);
        self.pitch_write_idx = 0;
        let period = self.pitch_buffer.len() as f32 * 0.5;
        self.d0 = period * 0.25;
        self.d1 = period * 0.125;
        self.ring_phase = 0.0;
        self.lfo_phase = 0.0;
        self.octave_phase = 0.0;
        self.hp_prev_in = 0.0;
        self.hp_prev_out = 0.0;
        self.lp_state = 0.0;
        self.fb_tap = 0.0;
        self.rng = self.seed;
        self.grain_timer = 0;
        self.grain_target = 0.0;
        self.grain_env = 0.0;
        self.grain_mix_target = 0.0;
        self.grain_mix = 0.0;
    }
}

impl Default for State {
    fn default() -> Self {
        Self::new(pedal_shared::TUNING_RATE)
    }
}

/// Immutable per-sample parameters.
pub struct Params {
    /// Delay time in ms.
    pub time_ms: f32,
    /// Feedback 0..0.9.
    pub feedback: f32,
    /// Glitter blend 0..1: a continuous octave plus gated, ring-mod air.
    pub sparkle: f32,
    /// Tone 0..1 on the feedback path.
    pub tone: f32,
}

/// xorshift32 — deterministic, no `rand`, no clock. Returns a value in `[0, 1)`.
fn next_rand(state: &mut State) -> f32 {
    let mut x = state.rng;
    x ^= x << 13;
    x ^= x >> 17;
    x ^= x << 5;
    if x == 0 {
        x = DEFAULT_SEED;
    }
    state.rng = x;
    // Top 24 bits are exactly representable in f32.
    (x >> 8) as f32 * (1.0 / 16_777_216.0)
}

/// Re-roll the twinkle grain: higher `sparkle` both raises the chance a grain
/// is on and opens its gate level, so low sparkle gives occasional isolated
/// twinkles and high sparkle a continuous glitter. Each grain also picks its
/// own random mixture of the octave and two-octave voices.
fn roll_grain(state: &mut State, sparkle: f32, sample_rate: f32) {
    let on = next_rand(state) < sparkle;
    state.grain_target = if on {
        let open = 0.4 + 0.6 * sparkle;
        (0.4 + 0.6 * next_rand(state)) * open
    } else {
        0.0
    };
    state.grain_mix_target = next_rand(state);
    let ms = GRAIN_MIN_MS + (GRAIN_MAX_MS - GRAIN_MIN_MS) * next_rand(state);
    let samples = (ms * sample_rate / 1000.0).round().max(1.0);
    state.grain_timer = samples as u32;
}

/// Process one sample. Returns the wet echo only; the box applies dry/wet.
pub fn process(input: f32, state: &mut State, params: &Params, sample_rate: f32) -> f32 {
    let sr = sample_rate.max(1.0);
    let input = if input.is_finite() { input } else { 0.0 };
    let time_ms = if params.time_ms.is_finite() { params.time_ms } else { 0.0 };

    let delay = (time_ms * sr / 1000.0).clamp(1.0, (state.buffer.len() as f32 * 0.5).max(1.0));
    let read_pos = state.write_idx as f32 - delay;
    let wet = read_ring(&state.buffer, read_pos);
    let wet = if wet.is_finite() { wet } else { 0.0 };

    // Heal poisoned filter/oscillator state instead of latching: a host glitch
    // must never mute the loop forever.
    if !state.hp_prev_in.is_finite() {
        state.hp_prev_in = 0.0;
    }
    if !state.hp_prev_out.is_finite() {
        state.hp_prev_out = 0.0;
    }
    if !state.lp_state.is_finite() {
        state.lp_state = 0.0;
    }
    if !state.d0.is_finite() {
        state.d0 = state.pitch_buffer.len() as f32 * 0.125;
    }
    if !state.d1.is_finite() {
        state.d1 = state.pitch_buffer.len() as f32 * 0.125;
    }
    if !state.ring_phase.is_finite() {
        state.ring_phase = 0.0;
    }
    if !state.lfo_phase.is_finite() {
        state.lfo_phase = 0.0;
    }
    if !state.octave_phase.is_finite() {
        state.octave_phase = 0.0;
    }
    if !state.grain_env.is_finite() {
        state.grain_env = 0.0;
    }
    if !state.grain_target.is_finite() {
        state.grain_target = 0.0;
    }
    if !state.grain_mix_target.is_finite() {
        state.grain_mix_target = 0.0;
    }
    if !state.grain_mix.is_finite() {
        state.grain_mix = 0.0;
    }

    let sparkle =
        if params.sparkle.is_finite() { params.sparkle } else { DEFAULT_SPARKLE }.clamp(0.0, 1.0);
    let fb_tap = if state.fb_tap.is_finite() { state.fb_tap } else { 0.0 };

    // Twinkle grain: re-roll every 8-20 ms, smoothed by attack/release
    // one-poles so the steps glitter instead of clicking. Each grain also
    // picks its own random mixture of the two octave voices.
    if state.grain_timer == 0 {
        roll_grain(state, sparkle, sr);
    }
    state.grain_timer = state.grain_timer.saturating_sub(1);
    let tau = if state.grain_target > state.grain_env { GRAIN_ATTACK_S } else { GRAIN_RELEASE_S };
    let coef = 1.0 / (tau * sr).max(1.0);
    state.grain_env += (state.grain_target - state.grain_env) * coef;
    let gate = state.grain_env.clamp(0.0, 1.0);
    let mix_coef = 1.0 / (GRAIN_MIX_S * sr).max(1.0);
    state.grain_mix += (state.grain_mix_target - state.grain_mix) * mix_coef;

    // Slow LFO detune on the two shifter ratios (a fraction of a percent,
    // opposite signs) so the voices shimmer and drift against each other.
    state.lfo_phase = wrap_phase(state.lfo_phase + std::f32::consts::TAU * DETUNE_HZ / sr);
    let detune = DETUNE_DEPTH * state.lfo_phase.sin();
    let one_ratio = OCTAVE_RATIO * (1.0 + detune);
    let two_ratio = TWO_OCTAVE_RATIO * (1.0 - detune);

    // Parallel one-octave and two-octave pitch shifters on one ring. Write
    // first so a zero-delay read sees the current sample, then sweep each
    // voice through its splice window.
    let mask = state.pitch_buffer.len() - 1;
    let period = state.pitch_buffer.len() as f32 * 0.5;
    state.pitch_buffer[state.pitch_write_idx] = fb_tap;
    state.pitch_write_idx = (state.pitch_write_idx + 1) & mask;
    let head = state.pitch_write_idx as f32 - 1.0;
    let one_octave = read_splice_pair(&state.pitch_buffer, head, &mut state.d0, period, one_ratio);
    let two_octaves = read_splice_pair(&state.pitch_buffer, head, &mut state.d1, period, two_ratio);

    // The glimmer sweeps slowly between one and two octaves while each grain
    // folds in its own random blend, so every mixture of the two appears and
    // sparkles in and out.
    state.octave_phase =
        wrap_phase(state.octave_phase + std::f32::consts::TAU * OCTAVE_MIX_HZ / sr);
    let sweep = 0.5 + 0.5 * state.octave_phase.sin();
    let blend = (0.5 * sweep + 0.5 * state.grain_mix.clamp(0.0, 1.0)).clamp(0.0, 1.0);
    let shifted = lerp(one_octave, two_octaves, blend);

    // Ring modulate the glimmer against the fixed sine carrier and high-pass
    // it: the airy top-end sparkle layer.
    let ring_hz = RING_HZ.min(sr * 0.45);
    state.ring_phase = wrap_phase(state.ring_phase + std::f32::consts::TAU * ring_hz / sr);
    let ringing = shifted * state.ring_phase.sin();
    let hp = one_pole_hp(ringing, &mut state.hp_prev_in, &mut state.hp_prev_out, SPARKLE_HP_HZ, sr);
    let glitter = hp * gate;

    // `sparkle` blends the clean echo into the full-band shifted voice so the
    // octave sings with the echo (not only as high-passed air), and lays the
    // gated ring-mod sparkle on top. The sqrt curve brings the octave in
    // quickly as the knob leaves zero.
    let octave_gain = sparkle.sqrt();
    let mixed = lerp(fb_tap, shifted, octave_gain) + glitter * 0.55 * sparkle;

    // Tone the feedback path (same curve as the halo shimmer); the octave is
    // mixed into the wet output after the filter, so a dark tone setting
    // cannot hide it. A non-finite tone falls back to the default instead of
    // poisoning the cutoff.
    let tone = if params.tone.is_finite() { params.tone } else { DEFAULT_TONE }.clamp(0.0, 1.0);
    let cutoff = 400.0 + tone * 7_000.0;
    state.lp_state = one_pole_lp(fb_tap, state.lp_state, cutoff, sr);
    let fb_in = state.lp_state;
    let wet_out = mixed;

    let fb = if params.feedback.is_finite() { params.feedback } else { 0.0 }.clamp(0.0, 0.9);
    state.buffer[state.write_idx] = input + fb_in * fb;
    state.write_idx = (state.write_idx + 1) & (state.buffer.len() - 1);
    state.fb_tap = wet;

    wet_out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(time: f32, fb: f32, sparkle: f32, tone: f32) -> Params {
        Params { time_ms: time, feedback: fb, sparkle, tone }
    }

    /// Energy of the second difference: a simple high-frequency emphasis.
    fn hf_energy(buf: &[f32], from: usize, to: usize) -> f32 {
        let mut sum = 0.0_f32;
        for i in from + 2..to {
            let d = buf[i] - 2.0 * buf[i - 1] + buf[i - 2];
            sum += d * d;
        }
        sum
    }

    #[test]
    fn impulse_returns_at_delay_time() {
        let sr = 44_100.0;
        let mut state = State::default();
        let time = (420.0 * sr / 1000.0) as usize;
        let n = time + 1000;
        let mut peak_at = 0;
        let mut peak = 0.0_f32;
        for i in 0..n {
            let input = if i == 0 { 1.0 } else { 0.0 };
            let out = process(input, &mut state, &params(420.0, 0.5, 0.0, 1.0), sr);
            if out.abs() > peak {
                peak = out.abs();
                peak_at = i;
            }
        }
        assert!(
            ((peak_at as isize - time as isize).abs() as f32 / time as f32) < 0.05,
            "echo at ~{time}, got {peak_at}"
        );
    }

    #[test]
    fn sparkle_adds_high_frequency_energy() {
        let sr = 44_100.0;
        let time = (100.0 * sr / 1000.0) as usize;
        let run = |sparkle: f32| {
            let mut state = State::default();
            let n = time * 4;
            let mut out = vec![0.0_f32; n];
            for (i, sample) in out.iter_mut().enumerate() {
                let burst = if i < 400 {
                    0.4 * (std::f32::consts::TAU * 440.0 * i as f32 / sr).sin()
                } else {
                    0.0
                };
                *sample = process(burst, &mut state, &params(100.0, 0.8, sparkle, 1.0), sr);
            }
            hf_energy(&out, time * 2 + 100, time * 3 - 100)
        };
        let plain = run(0.0);
        let sparkled = run(1.0);
        assert!(sparkled > plain * 1.5, "sparkle should add HF energy: {plain} vs {sparkled}");
    }

    #[test]
    fn deterministic_and_clear_restores_fresh_output() {
        let sr = 48_000.0;
        let n = 16_000;
        let render = |state: &mut State| {
            let mut out = vec![0.0_f32; n];
            for (i, sample) in out.iter_mut().enumerate() {
                let input = if i < 800 {
                    0.3 * (std::f32::consts::TAU * 330.0 * i as f32 / sr).sin()
                } else {
                    0.0
                };
                *sample = process(input, state, &params(80.0, 0.7, 0.55, 0.6), sr);
            }
            out
        };

        let mut a = State::new_seeded(sr, 12_345);
        let first = render(&mut a);
        let mut b = State::new_seeded(sr, 12_345);
        let second = render(&mut b);
        assert_eq!(first, second, "two identical runs must be bit-identical");

        a.clear();
        let cleared = render(&mut a);
        assert_eq!(first, cleared, "clear() must reproduce fresh output");
    }

    #[test]
    fn output_stays_bounded_with_high_feedback() {
        let sr = 48_000.0;
        let mut state = State::default();
        let mut peak = 0.0_f32;
        for i in 0..48_000 {
            let input = 0.8 * (std::f32::consts::TAU * 220.0 * i as f32 / sr).sin();
            let out = process(input, &mut state, &params(30.0, 0.9, 1.0, 1.0), sr);
            assert!(out.is_finite(), "non-finite output at {i}");
            peak = peak.max(out.abs());
        }
        assert!(peak < 32.0, "output blew up: peak {peak}");
    }

    #[test]
    fn different_seeds_give_different_output() {
        let sr = 48_000.0;
        let n = 20_000;
        let run = |seed: u32| {
            let mut state = State::new_seeded(sr, seed);
            let mut out = vec![0.0_f32; n];
            for (i, sample) in out.iter_mut().enumerate() {
                let input = if i < 600 {
                    0.3 * (std::f32::consts::TAU * 440.0 * i as f32 / sr).sin()
                } else {
                    0.0
                };
                *sample = process(input, &mut state, &params(60.0, 0.75, 0.55, 0.7), sr);
            }
            out
        };
        let a = run(1);
        let b = run(2);
        let max_diff = a.iter().zip(b.iter()).map(|(x, y)| (x - y).abs()).fold(0.0_f32, f32::max);
        assert!(max_diff > 1e-6, "seeds must change the glitter: diff {max_diff}");
    }

    /// A 220 Hz tone through Sparkle must carry an audible octave line at
    /// 440 Hz, not just high-passed ring-mod air.
    #[test]
    fn sparkle_sings_a_clear_octave_above_the_echo() {
        let sr = 48_000.0;
        let mut state = State::default();
        let mut out = vec![0.0_f32; 3 * 48_000];
        for (i, sample) in out.iter_mut().enumerate() {
            let input = 0.5 * (std::f32::consts::TAU * 220.0 * i as f32 / sr).sin();
            *sample = process(input, &mut state, &params(300.0, 0.75, 0.55, 0.5), sr);
        }
        let seg = &out[96_000..144_000];
        let mag = |hz: f32| {
            let c = 2.0 * (std::f32::consts::TAU * hz / sr).cos();
            let (mut s1, mut s2) = (0.0f32, 0.0f32);
            for &v in seg {
                let s0 = v + c * s1 - s2;
                s2 = s1;
                s1 = s0;
            }
            (s1 * s1 + s2 * s2 - c * s1 * s2).sqrt() / seg.len() as f32
        };
        let fundamental = mag(220.0);
        let octave = mag(440.0);
        assert!(
            octave > fundamental * 0.4,
            "sparkle must sing a clear octave over the echo: 220 {fundamental:.4} vs 440 {octave:.4}"
        );
    }

    #[test]
    fn octave_mixture_spans_one_octave_to_two_octave_blends() {
        let sr = 48_000.0;
        let mut state = State::default();
        let mut min_blend = f32::INFINITY;
        let mut max_blend = f32::NEG_INFINITY;
        for i in 0..96_000 {
            let input = 0.3 * (std::f32::consts::TAU * 330.0 * i as f32 / sr).sin();
            process(input, &mut state, &params(50.0, 0.8, 1.0, 0.7), sr);
            let sweep = 0.5 + 0.5 * state.octave_phase.sin();
            let blend = (0.5 * sweep + 0.5 * state.grain_mix).clamp(0.0, 1.0);
            min_blend = min_blend.min(blend);
            max_blend = max_blend.max(blend);
        }
        assert!(
            min_blend < 0.35 && max_blend > 0.65,
            "the sweep and grains must visit one-octave and two-octave mixtures: {min_blend}..{max_blend}"
        );
        assert!(
            (state.d0 - state.d1).abs() > 1e-3,
            "the two pitch voices must advance at different rates"
        );
    }
}
