use pedal_shared::{
    lerp, rate_samples_pow2, read_ring, tone_to_cutoff, wrap_phase, CachedOnePoleLP,
};

pub(crate) const DEFAULT_MIX: f32 = 0.52;
pub(crate) const DEFAULT_MODE_WARM: bool = false;

const BUFFER_LEN: usize = 8192;

pub(crate) struct State {
    pub(crate) buffer: Vec<f32>,
    pub(crate) write: usize,
    pub(crate) phase: f32,
    pub(crate) lp: CachedOnePoleLP,
}

impl State {
    /// State for `sample_rate`; the chorus ring is a duration, so it grows
    /// with the rate.
    pub fn new(sample_rate: f32) -> Self {
        Self { buffer: vec![0.0; rate_samples_pow2(BUFFER_LEN, sample_rate)], ..Self::default() }
    }
}

impl Default for State {
    fn default() -> Self {
        Self { buffer: vec![0.0; BUFFER_LEN], write: 0, phase: 0.0, lp: CachedOnePoleLP::new() }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Params {
    pub(crate) rate: f32,
    pub(crate) depth: f32,
    pub(crate) mix: f32,
    pub(crate) mode_warm: bool,
}

pub(crate) fn process(
    input: f32,
    state: &mut State,
    sample_rate: f32,
    side: f32,
    params: Params,
) -> f32 {
    let rate = params.rate.clamp(0.0, 1.0);
    let depth = params.depth.clamp(0.0, 1.0);
    let mix = params.mix.clamp(0.0, 1.0);
    let sample_rate = sample_rate.max(1.0);

    let hz = 0.07 + rate * 2.6;
    state.phase = wrap_phase(state.phase + std::f32::consts::TAU * hz / sample_rate);
    let phase_r = state.phase + side * 0.75;
    let base_ms = if params.mode_warm { 15.5 } else { 11.0 };
    let depth_ms = 0.7 + depth * 8.3;
    let delay_ms = (base_ms + phase_r.sin() * depth_ms).clamp(1.0, 36.0);
    let feedback = if params.mode_warm { 0.18 } else { 0.12 } + depth * 0.22;

    let write = state.write as f32;
    let delay_samples = delay_ms * sample_rate / 1000.0;
    let delayed = read_ring(&state.buffer, write - delay_samples);
    state.buffer[state.write] = (input + delayed * feedback).clamp(-1.2, 1.2);
    state.write = (state.write + 1) % state.buffer.len();

    let cutoff = tone_to_cutoff(if params.mode_warm { depth * 0.5 } else { depth }, 900.0, 9_500.0);
    let delayed_lp = state.lp.process(delayed, cutoff, sample_rate);
    let wet = if params.mode_warm {
        delayed_lp * 0.75 + delayed * 0.25
    } else {
        delayed * 0.85 + delayed_lp * 0.15
    };
    lerp(input, wet, mix)
}
