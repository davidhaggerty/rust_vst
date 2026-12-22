//! Shimmer echo stage.
//!
//! A feedback delay whose repeats are *raised an octave*: each trip around
//! the loop the echo is resampled through a dual-voice pitch shifter (the
//! same sin² crossfade the reverse stage and PitchWitch use) and toned, then
//! fed back — the classic soaring "shimmer" repeat that climbs like a choir.
//! `shimmer` blends the shifted path against the clean feedback. `aura`
//! adds a parallel fifth-up voice, slow detune breathing, and an air sheen;
//! at zero the original octave-only character is reproduced exactly.

use pedal_shared::{lerp, one_pole_hp, one_pole_lp, rate_samples_pow2, read_ring};

pub const BUFFER_SIZE: usize = 131_072; // power of two, ~3 s at 44.1 kHz

/// Octave-up resampler ring (feedback path) — a duration, like every ring
/// here, so the crossfade window is the same length at any host rate.
pub const SHIMMER_BUFFER: usize = 4_096;

pub const DEFAULT_SHIMMER: f32 = 0.5;
pub const DEFAULT_MIX: f32 = 0.4;
pub const DEFAULT_TONE: f32 = 0.5;
pub const DEFAULT_AURA: f32 = 0.35;

/// Breath rate of the slow detune LFO (Hz).
const BREATH_HZ: f32 = 0.22;
/// One-pole air high-pass corner (Hz).
const AIR_HZ: f32 = 2_400.0;

/// Per-channel state.
#[derive(Clone)]
pub struct State {
    pub buffer: Vec<f32>,
    pub write_idx: usize,
    /// Octave-up resampler ring (the shimmer path).
    pub shim_buffer: Vec<f32>,
    pub shim_write_idx: usize,
    /// Voice offsets (samples, in `[0, PERIOD)`). Kept exactly `PERIOD/2`
    /// apart so the windows always sum to 1.
    pub d0: f32,
    /// Parallel fifth-up resampler ring and its own voice offset.
    pub fifth_buffer: Vec<f32>,
    pub fifth_write_idx: usize,
    pub d5: f32,
    /// Air high-pass state and the slow detune LFO phase (0..1).
    pub air_in: f32,
    pub air_out: f32,
    pub breath_phase: f32,
    pub lp_state: f32,
    pub fb_tap: f32,
}

impl State {
    /// State for `sample_rate`; the halo's looping delay is a duration, so the
    /// ring grows with the rate.
    pub fn new(sample_rate: f32) -> Self {
        let shim_buffer = vec![0.0; rate_samples_pow2(SHIMMER_BUFFER, sample_rate)];
        let fifth_buffer = vec![0.0; rate_samples_pow2(SHIMMER_BUFFER, sample_rate)];
        let period = shim_buffer.len() as f32 * 0.5;
        Self {
            buffer: vec![0.0; rate_samples_pow2(BUFFER_SIZE, sample_rate)],
            write_idx: 0,
            shim_buffer,
            shim_write_idx: 0,
            d0: period * 0.25,
            fifth_buffer,
            fifth_write_idx: 0,
            d5: period * 0.25,
            air_in: 0.0,
            air_out: 0.0,
            breath_phase: 0.0,
            lp_state: 0.0,
            fb_tap: 0.0,
        }
    }

    pub fn clear(&mut self) {
        self.buffer.fill(0.0);
        self.write_idx = 0;
        self.shim_buffer.fill(0.0);
        self.shim_write_idx = 0;
        let period = self.shim_buffer.len() as f32 * 0.5;
        self.d0 = period * 0.25;
        self.fifth_buffer.fill(0.0);
        self.fifth_write_idx = 0;
        self.d5 = period * 0.25;
        self.air_in = 0.0;
        self.air_out = 0.0;
        self.breath_phase = 0.0;
        self.lp_state = 0.0;
        self.fb_tap = 0.0;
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
    /// Shimmer blend 0..1 (octave-up in the feedback path).
    pub shimmer: f32,
    /// Tone 0..1 on the feedback path.
    pub tone: f32,
    /// Mystical layer 0..1: fifth voice, detune breath, and air sheen.
    /// Zero is exactly the original octave-only shimmer.
    pub aura: f32,
}

/// Octave-up resampler: two read voices half a window apart sweep through the
/// ring at ratio 2.0, crossfaded by sin² windows that always sum to 1 — the
/// same trick as the reverse stage and PitchWitch's shifter. `ratio` carries
/// the optional slow detune; exactly 2.0 is the original, static shifter.
fn octave_up(input: f32, state: &mut State, ratio: f32) -> f32 {
    let mask = state.shim_buffer.len() - 1;
    let period = state.shim_buffer.len() as f32 * 0.5;

    // Write first so a zero-delay read sees the current sample.
    state.shim_buffer[state.shim_write_idx] = input;
    state.shim_write_idx = (state.shim_write_idx + 1) & mask;

    let w = state.shim_write_idx as f32 - 1.0;
    pedal_shared::read_windowed_pair(&state.shim_buffer, w, &mut state.d0, period, ratio)
}

/// Parallel fifth-up voice (ratio 3/2) in its own ring, so it stays offset
/// from the octave and can drift independently under the breath LFO.
fn fifth_up(input: f32, state: &mut State, ratio: f32) -> f32 {
    let mask = state.fifth_buffer.len() - 1;
    let period = state.fifth_buffer.len() as f32 * 0.5;

    state.fifth_buffer[state.fifth_write_idx] = input;
    state.fifth_write_idx = (state.fifth_write_idx + 1) & mask;

    let w = state.fifth_write_idx as f32 - 1.0;
    pedal_shared::read_windowed_pair(&state.fifth_buffer, w, &mut state.d5, period, ratio)
}

/// Process one sample.
pub fn process(input: f32, state: &mut State, params: &Params, sample_rate: f32) -> f32 {
    let sr = sample_rate.max(1.0);
    let delay =
        (params.time_ms * sr / 1000.0).clamp(1.0, (state.buffer.len() as f32 * 0.5).max(1.0));

    let read_pos = state.write_idx as f32 - delay;
    let wet = read_ring(&state.buffer, read_pos);

    // Feedback path: clean echo + shimmered (octave-up) echo. The octave comes
    // from a real resampling pitch shift — the same dual-voice sin² crossfade
    // as the reverse stage — not a rectifier, which only "doubles" a sine and
    // turns real material into harmonic mush.
    let fb_sig = state.fb_tap;
    let shimmer = params.shimmer.clamp(0.0, 1.0);
    let aura = if params.aura.is_finite() { params.aura.clamp(0.0, 1.0) } else { 0.0 };
    let mixed = if aura > 0.0 {
        // A fraction-of-a-percent, sub-Hertz sweep of the read offsets makes
        // the dual voices drift against each other like a choir breathing.
        // Opposite phases keep the two shifts from moving in lockstep.
        let mut phase = if state.breath_phase.is_finite() { state.breath_phase } else { 0.0 };
        phase += BREATH_HZ / sr;
        phase -= phase.floor();
        state.breath_phase = phase;
        let breath = (std::f32::consts::TAU * phase).sin();
        let detune = 0.004 * aura * breath;
        let octave = octave_up(fb_sig, state, 2.0 + detune);
        let fifth = fifth_up(fb_sig, state, 1.5 - detune);

        let shifted = lerp(octave, fifth, 0.5 * aura);
        // A high-passed highlight adds air without a low-end swell.
        if !state.air_in.is_finite() {
            state.air_in = 0.0;
        }
        if !state.air_out.is_finite() {
            state.air_out = 0.0;
        }
        let air = one_pole_hp(shifted, &mut state.air_in, &mut state.air_out, AIR_HZ, sr);
        let air = if air.is_finite() { air } else { 0.0 };
        lerp(fb_sig, shifted + air * 0.3 * aura, shimmer)
    } else {
        let octave = octave_up(fb_sig, state, 2.0);
        lerp(fb_sig, octave, shimmer)
    };

    // Tone the feedback.
    let cutoff = 400.0 + params.tone * 7_000.0;
    state.lp_state = one_pole_lp(mixed, state.lp_state, cutoff, sr);
    let fb_in = state.lp_state;

    state.buffer[state.write_idx] = input + fb_in * params.feedback.clamp(0.0, 0.9);
    state.write_idx = (state.write_idx + 1) & (state.buffer.len() - 1);
    state.fb_tap = wet;

    wet
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(time: f32, fb: f32, shimmer: f32, tone: f32, aura: f32) -> Params {
        Params { time_ms: time, feedback: fb, shimmer, tone, aura }
    }

    /// The original octave-only loop, kept as an oracle for `aura == 0`.
    fn legacy_process(input: f32, state: &mut State, p: &Params, sr: f32) -> f32 {
        let delay =
            (p.time_ms * sr / 1000.0).clamp(1.0, (state.buffer.len() as f32 * 0.5).max(1.0));
        let wet = read_ring(&state.buffer, state.write_idx as f32 - delay);

        let fb_sig = state.fb_tap;
        let mask = state.shim_buffer.len() - 1;
        let period = state.shim_buffer.len() as f32 * 0.5;
        state.shim_buffer[state.shim_write_idx] = fb_sig;
        state.shim_write_idx = (state.shim_write_idx + 1) & mask;
        let w = state.shim_write_idx as f32 - 1.0;
        let octave =
            pedal_shared::read_windowed_pair(&state.shim_buffer, w, &mut state.d0, period, 2.0);
        let mixed = lerp(fb_sig, octave, p.shimmer.clamp(0.0, 1.0));

        let cutoff = 400.0 + p.tone * 7_000.0;
        state.lp_state = one_pole_lp(mixed, state.lp_state, cutoff, sr);
        state.buffer[state.write_idx] = input + state.lp_state * p.feedback.clamp(0.0, 0.9);
        state.write_idx = (state.write_idx + 1) & (state.buffer.len() - 1);
        state.fb_tap = wet;
        wet
    }

    fn crossings(buf: &[f32], from: usize, to: usize, sr: f32) -> f32 {
        let mut count = 0.0_f32;
        let mut prev = buf[from];
        for &s in &buf[from + 1..to] {
            if (prev <= 0.0 && s > 0.0) || (prev >= 0.0 && s < 0.0) {
                count += 1.0;
            }
            prev = s;
        }
        count / ((to - from) as f32 / sr)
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
            let out = process(input, &mut state, &params(420.0, 0.5, 0.0, 1.0, 0.0), sr);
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
    fn shimmer_raises_the_repeat_pitch() {
        // A 440 Hz burst into the loop: with shimmer the *second* echo region
        // crosses more often (rectified -> ~880 Hz) than with shimmer 0.
        let sr = 44_100.0;
        let run = |shimmer: f32| {
            let mut state = State::default();
            let time = (100.0 * sr / 1000.0) as usize; // 4410
            let n = time * 4;
            let mut out = vec![0.0_f32; n];
            for (i, sample) in out.iter_mut().enumerate() {
                let burst = if i < 400 {
                    0.4 * (std::f32::consts::TAU * 440.0 * i as f32 / sr).sin()
                } else {
                    0.0
                };
                *sample = process(burst, &mut state, &params(100.0, 0.8, shimmer, 1.0, 0.0), sr);
            }
            // Count crossings in the second echo region (2..3 delay times).
            crossings(&out, time * 2 + 100, time * 3 - 100, sr)
        };
        let plain = run(0.0);
        let shimmered = run(1.0);
        assert!(
            shimmered > plain * 1.2,
            "shimmer should raise the repeat pitch: {plain} vs {shimmered}"
        );
    }

    fn tone_energy(buf: &[f32], from: usize, to: usize, hz: f32, sr: f32) -> f32 {
        let mut re = 0.0_f32;
        let mut im = 0.0_f32;
        for (i, &s) in buf[from..to].iter().enumerate() {
            let phase = std::f32::consts::TAU * hz * i as f32 / sr;
            re += s * phase.cos();
            im += s * phase.sin();
        }
        re * re + im * im
    }

    #[test]
    fn aura_zero_matches_original_octave_only_loop() {
        let sr = 44_100.0;
        let p = params(37.0, 0.83, 1.0, 0.72, 0.0);
        let mut current = State::default();
        let mut legacy = State::default();
        let mut seed = 0x1234_5678_u32;
        for i in 0..20_000 {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let input = if i % 5_000 == 0 {
                0.9
            } else {
                0.35 * ((seed >> 8) as f32 / (1 << 24) as f32 - 0.5)
                    + 0.2 * (std::f32::consts::TAU * 330.0 * i as f32 / sr).sin()
            };
            let got = process(input, &mut current, &p, sr);
            let expected = legacy_process(input, &mut legacy, &p, sr);
            assert_eq!(got.to_bits(), expected.to_bits(), "sample {i}");
        }
        assert_eq!(current.d0.to_bits(), legacy.d0.to_bits());
        assert_eq!(current.fb_tap.to_bits(), legacy.fb_tap.to_bits());
        assert_eq!(current.write_idx, legacy.write_idx);
    }

    #[test]
    fn aura_adds_fifth_and_high_frequency_richness() {
        let sr = 44_100.0;
        let run = |aura: f32| {
            let mut state = State::default();
            let n = (0.36 * sr) as usize;
            let mut out = vec![0.0_f32; n];
            for (i, sample) in out.iter_mut().enumerate() {
                let burst = if i < (0.12 * sr) as usize {
                    0.4 * (std::f32::consts::TAU * 440.0 * i as f32 / sr).sin()
                } else {
                    0.0
                };
                *sample = process(burst, &mut state, &params(100.0, 0.65, 1.0, 0.5, aura), sr);
            }
            out
        };
        let plain = run(0.0);
        let mystic = run(1.0);
        let from = (0.16 * sr) as usize;
        let to = from + (0.2 * sr) as usize; // exactly 132 cycles at 660 Hz
        let plain_fifth = tone_energy(&plain, from, to, 660.0, sr);
        let mystic_fifth = tone_energy(&mystic, from, to, 660.0, sr);
        assert!(
            mystic_fifth > plain_fifth * 1.3,
            "aura should add a fifth-up voice: {plain_fifth} vs {mystic_fifth}"
        );
        let plain_hf = tone_energy(&plain, from, to, 1_320.0, sr);
        let mystic_hf = tone_energy(&mystic, from, to, 1_320.0, sr);
        assert!(
            mystic_hf > plain_hf * 3.0,
            "aura should add fifth-harmonic high-frequency sheen: {plain_hf} vs {mystic_hf}"
        );
    }

    #[test]
    fn shimmer_is_deterministic_and_clear_resets_it() {
        let sr = 44_100.0;
        let p = params(53.0, 0.7, 1.0, 0.6, DEFAULT_AURA);
        let run = |state: &mut State, first: usize, n: usize| {
            let mut out = Vec::new();
            for i in first..first + n {
                let input = if i % 3_000 == 0 {
                    0.8
                } else {
                    0.2 * (std::f32::consts::TAU * 523.0 * i as f32 / sr).sin()
                };
                out.push(process(input, state, &p, sr));
            }
            out
        };
        let mut a = State::default();
        let mut b = State::default();
        assert_eq!(run(&mut a, 0, 12_000), run(&mut b, 0, 12_000));

        a.clear();
        assert_eq!(a.write_idx, 0);
        assert_eq!(a.shim_write_idx, 0);
        assert_eq!(a.fifth_write_idx, 0);
        assert_eq!(a.d0, a.shim_buffer.len() as f32 * 0.125);
        assert_eq!(a.d5, a.fifth_buffer.len() as f32 * 0.125);
        assert_eq!(a.breath_phase, 0.0);
        assert_eq!(a.air_in, 0.0);
        assert_eq!(a.air_out, 0.0);
        assert_eq!(a.lp_state, 0.0);
        assert_eq!(a.fb_tap, 0.0);
        assert!(a.buffer.iter().all(|&s| s == 0.0));
        assert!(a.shim_buffer.iter().all(|&s| s == 0.0));
        assert!(a.fifth_buffer.iter().all(|&s| s == 0.0));
        b.clear();
        assert_eq!(run(&mut a, 0, 12_000), run(&mut b, 0, 12_000));
    }

    #[test]
    fn high_feedback_stays_bounded_with_aura() {
        let sr = 22_050.0;
        let mut state = State::new(sr);
        let p = params(50.0, 0.9, 1.0, 1.0, 1.0);
        let mut seed = 0xdead_beef_u32;
        for i in 0..60_000 {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            let input = 0.8 * (std::f32::consts::TAU * 220.0 * i as f32 / sr).sin()
                + 0.1 * ((seed >> 9) as f32 / (1 << 23) as f32 - 1.0);
            let out = process(input, &mut state, &p, sr);
            assert!(out.is_finite() && out.abs() < 4.0, "sample {i}: {out}");
            assert!(state.fb_tap.is_finite() && state.d0.is_finite() && state.d5.is_finite());
        }
    }
}
