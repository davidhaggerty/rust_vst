use pedal_shared::{lerp, read_ring, wrap_phase};

pub(crate) const DEFAULT_DETUNE: f32 = 0.42;
pub(crate) const DEFAULT_SPREAD: f32 = 0.50;
pub(crate) const DEFAULT_MIX: f32 = 0.55;
pub(crate) const DEFAULT_MODE_WIDE: bool = true;

use pedal_shared::rate_samples_pow2;

const BUFFER_LEN: usize = 4096;

pub(crate) struct State {
    pub(crate) buffer: Vec<f32>,
    pub(crate) write: usize,
    pub(crate) phase_a: f32,
    pub(crate) phase_b: f32,
}

impl State {
    /// State for `sample_rate`; the unison ring is a duration, so it grows
    /// with the rate.
    pub fn new(sample_rate: f32) -> Self {
        Self { buffer: vec![0.0; rate_samples_pow2(BUFFER_LEN, sample_rate)], ..Self::default() }
    }
}

impl Default for State {
    fn default() -> Self {
        Self {
            buffer: vec![0.0; BUFFER_LEN],
            write: 0,
            phase_a: 0.0,
            phase_b: std::f32::consts::TAU * 0.31,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Params {
    pub(crate) detune: f32,
    pub(crate) spread: f32,
    pub(crate) mix: f32,
    pub(crate) mode_wide: bool,
}

pub(crate) fn process(
    input: f32,
    state: &mut State,
    sample_rate: f32,
    side: f32,
    params: Params,
) -> f32 {
    let detune = params.detune.clamp(0.0, 1.0);
    let spread = params.spread.clamp(0.0, 1.0);
    let mix = params.mix.clamp(0.0, 1.0);
    let sample_rate = sample_rate.max(1.0);

    let rate_a = 0.06 + detune * 0.65;
    let rate_b = 0.11 + detune * 0.82;
    state.phase_a = wrap_phase(state.phase_a + std::f32::consts::TAU * rate_a / sample_rate);
    state.phase_b = wrap_phase(state.phase_b + std::f32::consts::TAU * rate_b / sample_rate);

    let base_ms = if params.mode_wide { 7.8 } else { 4.6 };
    let width_ms = 0.35 + spread * 2.15;
    let detune_ms = 0.12 + detune * 2.8;
    let v1_ms = (base_ms + state.phase_a.sin() * detune_ms + side * width_ms).clamp(0.8, 26.0);
    let v2_ms =
        (base_ms * 1.25 + state.phase_b.sin() * detune_ms * 1.1 - side * width_ms).clamp(0.8, 30.0);
    let v3_ms = (base_ms * 0.72
        + (state.phase_a * 0.63 + state.phase_b * 0.37).sin() * detune_ms * 0.55)
        .clamp(0.8, 18.0);

    let write = state.write as f32;
    let ms_to_samples = sample_rate / 1000.0;
    let v1 = read_ring(&state.buffer, write - v1_ms * ms_to_samples);
    let v2 = read_ring(&state.buffer, write - v2_ms * ms_to_samples);
    let v3 = read_ring(&state.buffer, write - v3_ms * ms_to_samples);

    state.buffer[state.write] = input;
    state.write = (state.write + 1) % state.buffer.len();

    let wet = ((v1 + v2 + v3) * (1.0 / 3.0) * (0.84 + detune * 0.28) + input * 0.22).tanh();
    lerp(input, wet, mix)
}
