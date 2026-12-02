use pedal_shared::{lerp, read_ring};

pub(crate) const DEFAULT_SPRAY: f32 = 0.45;
pub(crate) const DEFAULT_MIX: f32 = 0.40;
pub(crate) const DEFAULT_MODE_SCATTER: bool = false;

use pedal_shared::rate_samples_pow2;

const BUFFER_LEN: usize = 16_384;

pub(crate) struct State {
    pub(crate) buffer: Vec<f32>,
    pub(crate) write: usize,
    pub(crate) read: f32,
    pub(crate) grains_left: usize,
    pub(crate) grain_len: usize,
    pub(crate) pitch: f32,
    pub(crate) rand: f32,
}

impl State {
    /// State for `sample_rate`; the grain source buffer is a duration, so a
    /// 130 ms grain is 130 ms at any rate.
    pub fn new(sample_rate: f32) -> Self {
        Self { buffer: vec![0.0; rate_samples_pow2(BUFFER_LEN, sample_rate)], ..Self::default() }
    }
}

impl Default for State {
    fn default() -> Self {
        Self {
            buffer: vec![0.0; BUFFER_LEN],
            write: 0,
            read: 0.0,
            grains_left: 0,
            grain_len: 1,
            pitch: 1.0,
            rand: 0.27,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Params {
    pub(crate) size: f32,
    pub(crate) spray: f32,
    pub(crate) mix: f32,
    pub(crate) mode_scatter: bool,
}

pub(crate) fn process(input: f32, state: &mut State, sample_rate: f32, params: Params) -> f32 {
    let size = params.size.clamp(0.0, 1.0);
    let spray = params.spray.clamp(0.0, 1.0);
    let mix = params.mix.clamp(0.0, 1.0);

    state.buffer[state.write] = input;
    state.write = (state.write + 1) % state.buffer.len();

    if state.grains_left == 0 {
        state.rand = hash(state.rand);
        let length = (sample_rate * (0.010 + size * 0.130)) as usize;
        state.grain_len = length.max(32).min((state.buffer.len() / 4).max(1));
        state.grains_left = state.grain_len;

        let max_jump = (state.grain_len as f32 * (1.4 + spray * 8.6)) as usize;
        let jump = (state.rand * max_jump as f32) as usize + state.grain_len;
        let len = state.buffer.len();
        let read_idx = (state.write + len - (jump % len)) % len;
        state.read = read_idx as f32;

        let jitter = (state.rand * 2.0 - 1.0) * spray * 0.85;
        state.pitch = if params.mode_scatter && state.rand > 0.78 {
            -1.0 - jitter.abs() * 0.55
        } else {
            // Keep playback slow enough to stay textured rather than
            // turning every delay wrap into a high-pitched ring.
            (1.0 + jitter).clamp(0.65, 1.35)
        };
    }

    let progress = 1.0 - state.grains_left as f32 / state.grain_len.max(1) as f32;
    let envelope = (progress * std::f32::consts::PI).sin().powi(2);
    let body = read_ring(&state.buffer, state.read) * (1.0 + size * 0.15);
    state.read = (state.read + state.pitch).rem_euclid(state.buffer.len() as f32);
    state.grains_left -= 1;

    let burst = if params.mode_scatter {
        (hash(state.rand + progress * 0.37) * 2.0 - 1.0) * spray * 0.18
    } else {
        0.0
    };
    let wet = (body + burst).tanh() * envelope;
    lerp(input, wet, mix)
}

#[inline]
fn hash(seed: f32) -> f32 {
    (seed * 1_664.0 + 101.0).fract().abs()
}
