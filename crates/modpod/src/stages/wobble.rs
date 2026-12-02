//! Wow & flutter tape stage.
//!
//! Two independent slow LFOs — a low-rate "wow" (smooth random at ~1 Hz)
//! and a higher "flutter" (sine at ~9 Hz) — modulate a tiny delay (0.5..
//! 3 ms) so the pitch wobbles like a worn tape transport. A warm LP and a
//! soft drive complete the "played through an old deck" color.

use pedal_shared::{
    fast_tanh, lerp, lfo_process, one_pole_lp, rate_samples_pow2, read_ring, LfoParams, LfoShape,
    LfoState,
};

pub const BUFFER_SIZE: usize = 4096; // power of two (~93 ms at 44.1 kHz)

pub const DEFAULT_WOW: f32 = 0.5;
pub const DEFAULT_FLUTTER: f32 = 0.4;
pub const DEFAULT_DRIVE: f32 = 0.2;

/// Per-channel state.
#[derive(Clone)]
pub struct State {
    pub buffer: Vec<f32>,
    pub write_idx: usize,
    pub wow_lfo: LfoState,
    pub flutter_lfo: LfoState,
    pub tone_state: f32,
}

impl State {
    /// State for `sample_rate`; the wow/flutter line is a duration, so it
    /// grows with the rate.
    pub fn new(sample_rate: f32) -> Self {
        Self { buffer: vec![0.0; rate_samples_pow2(BUFFER_SIZE, sample_rate)], ..Self::default() }
    }
}

impl Default for State {
    fn default() -> Self {
        Self {
            buffer: vec![0.0; BUFFER_SIZE],
            write_idx: 0,
            wow_lfo: LfoState::default(),
            flutter_lfo: LfoState::default(),
            tone_state: 0.0,
        }
    }
}

/// Immutable per-sample parameters.
pub struct Params {
    /// Wow amount 0..1 (smooth-random pitch drift).
    pub wow: f32,
    /// Flutter amount 0..1 (fast sine wobble).
    pub flutter: f32,
    /// Drive 0..1 (tape saturation).
    pub drive: f32,
    /// Tone 0..1 (tape high-end rolloff).
    pub tone: f32,
}

/// Map wow (0..1) to delay swing in ms.
pub fn wow_to_swing_ms(wow: f32) -> f32 {
    wow.clamp(0.0, 1.0) * 1.2
}

/// Map flutter (0..1) to delay swing in ms.
pub fn flutter_to_swing_ms(flutter: f32) -> f32 {
    flutter.clamp(0.0, 1.0) * 0.5
}

/// Process one sample.
pub fn process(input: f32, state: &mut State, params: &Params, sample_rate: f32) -> f32 {
    let sr = sample_rate.max(1.0);

    // Wow: smooth random at ~1.1 Hz; flutter: sine at ~9 Hz.
    let wow = lfo_process(
        &mut state.wow_lfo,
        &LfoParams {
            rate_hz: 1.1,
            shape: LfoShape::SmoothRandom,
            free_run: true,
            smooth_time_s: 0.25,
        },
        sr,
    );
    let flutter = lfo_process(
        &mut state.flutter_lfo,
        &LfoParams { rate_hz: 9.0, shape: LfoShape::Sine, free_run: true, smooth_time_s: 0.03 },
        sr,
    );

    // Tiny modulated delay: 1.5 ms base + wow/flutter swings.
    let swing = wow_to_swing_ms(params.wow) * wow + flutter_to_swing_ms(params.flutter) * flutter;
    let delay_ms = (1.5 + swing).max(0.5);
    let delay_samples = delay_ms * sr / 1000.0;

    let read_pos = state.write_idx as f32 - delay_samples;
    let wet = read_ring(&state.buffer, read_pos);

    // Drive (tape saturation, clean at 0).
    let driven = if params.drive > 0.001 {
        let g = 1.0 + params.drive * 2.0;
        lerp(wet, fast_tanh(wet * g), params.drive)
    } else {
        wet
    };

    // Tape rolloff.
    let cutoff = 800.0 + params.tone * 9_000.0;
    state.tone_state = one_pole_lp(driven, state.tone_state, cutoff, sr);

    state.buffer[state.write_idx] = input;
    state.write_idx = (state.write_idx + 1) & (state.buffer.len() - 1);

    state.tone_state
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wow_preserves_pitch_on_average() {
        // The delay is modulated around 1.5 ms, so over a long window the
        // output pitch stays the same on average (crossing-rate test).
        let sr = 44_100.0;
        let mut state = State::default();
        let n = (1.5 * sr) as usize;
        let mut out = vec![0.0_f32; n];
        for (i, sample) in out.iter_mut().enumerate() {
            let input = (std::f32::consts::TAU * 440.0 * i as f32 / sr).sin();
            *sample = process(
                input,
                &mut state,
                &Params { wow: 1.0, flutter: 1.0, drive: 0.0, tone: 1.0 },
                sr,
            );
        }
        let from = n / 3;
        let mut count = 0.0_f32;
        let mut prev = out[from];
        for &s in &out[from + 1..] {
            if (prev <= 0.0 && s > 0.0) || (prev >= 0.0 && s < 0.0) {
                count += 1.0;
            }
            prev = s;
        }
        let hz = count / ((n - from) as f32 / sr);
        assert!(
            (hz - 880.0).abs() / 880.0 < 0.12,
            "wow/flutter should wobble around 440 Hz, got {hz} crossings/s"
        );
    }

    #[test]
    fn silence_stays_silent() {
        let mut state = State::default();
        let p = Params { wow: 0.5, flutter: 0.4, drive: 0.2, tone: 0.5 };
        for _ in 0..4410 {
            let out = process(0.0, &mut state, &p, 44_100.0);
            assert!(out.abs() < 1e-6, "silence in, silence out");
        }
    }
}
