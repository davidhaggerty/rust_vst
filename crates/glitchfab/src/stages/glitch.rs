use pedal_shared::{lerp, quantize, read_ring, tone_to_cutoff, CachedOnePoleLP};
pub(crate) const DEFAULT_CHAOS: f32 = 0.58;
pub(crate) const DEFAULT_SIZE: f32 = 0.38;
pub(crate) const DEFAULT_CRUSH: f32 = 0.46;
pub(crate) const DEFAULT_MOTION: f32 = 0.36;
pub(crate) const DEFAULT_MODE_HYPER: bool = false;

/// How much of the crush path stays in the output between events, so the mode
/// keeps a lo-fi tint instead of going fully dry.
const IDLE_CRUSH: f32 = 0.45;

use pedal_shared::rate_samples_pow2;

const BUFFER_LEN: usize = 32_768;

pub(crate) struct State {
    pub(crate) buffer: Vec<f32>,
    pub(crate) write: usize,
    pub(crate) cooldown: usize,
    pub(crate) event_left: usize,
    pub(crate) event_len: usize,
    pub(crate) read_pos: f32,
    pub(crate) speed: f32,
    pub(crate) freeze: bool,
    pub(crate) hold: f32,
    /// Per-sample slope between quantized holds. A raw sample-and-hold steps
    /// the output every `downsample` samples, and those steps are the
    /// high-pitched ring this mode used to have; a linear ramp between the same
    /// quantized points keeps the crush without the buzz.
    pub(crate) hold_step: f32,
    pub(crate) ds_counter: f32,
    pub(crate) lp: CachedOnePoleLP,
    pub(crate) input_env: f32,
    /// Glided wet amount, so a slice handing back to the idle texture does not
    /// step the output level (that step was an audible click).
    pub(crate) wet_amount: f32,
    pub(crate) rand: f32,
}

impl State {
    /// State for `sample_rate`; the glitch buffer is a duration, so a slice
    /// holds the same number of milliseconds at any rate.
    pub fn new(sample_rate: f32) -> Self {
        Self { buffer: vec![0.0; rate_samples_pow2(BUFFER_LEN, sample_rate)], ..Self::default() }
    }
}

impl Default for State {
    fn default() -> Self {
        Self {
            buffer: vec![0.0; BUFFER_LEN],
            write: 0,
            cooldown: 0,
            event_left: 0,
            event_len: 1,
            read_pos: 0.0,
            speed: 1.0,
            freeze: false,
            hold: 0.0,
            hold_step: 0.0,
            ds_counter: 0.0,
            lp: CachedOnePoleLP::new(),
            input_env: 0.0,
            wet_amount: 0.0,
            rand: 0.19,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Params {
    pub(crate) density: f32,
    pub(crate) chaos: f32,
    pub(crate) size: f32,
    pub(crate) crush: f32,
    pub(crate) motion: f32,
    pub(crate) tone: f32,
    pub(crate) mix: f32,
    pub(crate) mode_hyper: bool,
}

pub(crate) fn process(
    input: f32,
    state: &mut State,
    sample_rate: f32,
    side: f32,
    params: Params,
) -> f32 {
    let density = params.density.clamp(0.0, 1.0);
    let chaos = params.chaos.clamp(0.0, 1.0);
    let size = params.size.clamp(0.0, 1.0);
    let crush = params.crush.clamp(0.0, 1.0);
    let motion = params.motion.clamp(0.0, 1.0);
    let tone = params.tone.clamp(0.0, 1.0);
    let mix = params.mix.clamp(0.0, 1.0);
    let sample_rate = sample_rate.max(1.0);

    state.buffer[state.write] = input;
    state.write = (state.write + 1) % state.buffer.len();
    if input.abs() < 0.002 {
        // Digital silence disarms the gate immediately. Near-silence is not
        // a hand-off from one stored slice to the next.
        state.input_env = 0.0;
    } else if state.event_left == 0 {
        state.input_env = (state.input_env * 0.9992).max(input.abs());
    }
    let activity = ((state.input_env - 0.015) / 0.10).clamp(0.0, 1.0);

    // Playback first: the next input can cancel a slice on the same sample.
    let mut glitched = input;
    let mut event_gain = 0.0;
    if state.event_left > 0 {
        let progress = 1.0 - state.event_left as f32 / state.event_len.max(1) as f32;
        let fade_in = (progress * 24.0).clamp(0.0, 1.0);
        let fade_out = ((1.0 - progress) * 8.0).clamp(0.0, 1.0);
        event_gain = fade_in * fade_out;
        glitched = read_ring(&state.buffer, state.read_pos);
        if !state.freeze {
            state.rand = hash(state.rand + 0.53);
            let jitter = (state.rand * 2.0 - 1.0) * (motion * 0.18 + chaos * 0.08);
            state.read_pos += state.speed + jitter;
        }
        state.event_left -= 1;
    }

    if activity > 0.0 {
        // Cooldown is the only gate after an event. While the source is live,
        // each eligible sample may start one short slice; no old tail or
        // zero crossing can re-arm the effect after the source stops.
        if state.cooldown > 0 {
            state.cooldown -= 1;
        } else if state.event_left == 0 {
            state.rand = hash(state.rand);
            let trigger_prob = (0.00015 + density * 0.0048 + size * 0.0016)
                * activity
                * if params.mode_hyper { 1.35 } else { 1.0 };
            if state.rand < trigger_prob {
                let min_len = (sample_rate * (0.010 + size * 0.018)) as usize;
                let max_len = (sample_rate * (0.028 + size * 0.120 + chaos * 0.080)) as usize;
                let event_len =
                    lerp(min_len as f32, max_len as f32, hash(state.rand + 0.11)).round() as usize;
                state.event_left = event_len.max(32);
                state.event_len = state.event_left;

                let jump = sample_rate * (0.010 + size * 0.140 + chaos * 0.060);
                let stereo_skew = side * jump * (0.05 + motion * 0.22);
                state.read_pos = state.write as f32 - jump - stereo_skew;

                let speed_rand = hash(state.rand + 0.37);
                let reverse_prob = if params.mode_hyper {
                    0.14 + chaos * 0.34 + motion * 0.18
                } else {
                    0.03 + chaos * 0.14 + motion * 0.08
                };
                state.speed = if speed_rand < reverse_prob {
                    -(0.68 + motion * 0.80 + chaos * 0.25)
                } else {
                    0.82 + motion * 0.90 + chaos * 0.20
                };
                state.freeze = hash(state.rand + 0.77) < (0.03 + size * 0.14 + chaos * 0.12);
                if state.freeze {
                    // A held sample is a click, not a pitch. Keep it brief
                    // enough to read as a stutter, not a sustained note.
                    state.event_left = state
                        .event_left
                        .min((sample_rate * (0.004 + size * 0.010)) as usize)
                        .max(32);
                }

                let cooldown_s = if params.mode_hyper {
                    0.014 + (1.0 - density) * 0.055
                } else {
                    0.028 + (1.0 - density) * 0.100
                };
                state.cooldown = (sample_rate * cooldown_s) as usize;
            }
        }
    }

    let tone_cutoff = tone_to_cutoff((tone - crush * 0.35 + 0.15).clamp(0.0, 1.0), 700.0, 13_500.0);
    // The crush input is the dry signal crossfaded into the slice by
    // `event_gain`, so switching the read head on cannot step the quantizer.
    let crushed_input = lerp(input, glitched, event_gain);

    let bits = if params.mode_hyper {
        (13.8 - crush * 9.4 - chaos * 1.6).clamp(3.0, 16.0)
    } else {
        (15.2 - crush * 8.0 - chaos * 0.8).clamp(4.0, 16.0)
    };
    let downsample = (1.0 + crush * 92.0 + size * 22.0 + motion * 16.0).round().clamp(1.0, 180.0);
    // Crushing holds a quantized sample for `downsample` samples. A raw hold
    // steps the output at the hold rate, and those steps are the steady
    // high-pitched buzz this mode used to carry; the hold is ramped between
    // the same quantized points instead, and the tone filter stays below the
    // hold's own rate so the ramp cannot ring.
    let cutoff = tone_cutoff.min(sample_rate / downsample.max(1.0) * 4.0);
    state.ds_counter += 1.0;
    if state.ds_counter >= downsample {
        state.ds_counter = 0.0;
        state.rand = hash(state.rand + 0.21);
        let hiss = (state.rand * 2.0 - 1.0) * (0.001 + crush * 0.012 + chaos * 0.008) * activity;
        let held = quantize((crushed_input + hiss).clamp(-1.2, 1.2), bits);
        state.hold_step = (held - state.hold) / downsample.max(1.0);
    }
    state.hold += state.hold_step;
    let lp_out = state.lp.process(state.hold, cutoff, sample_rate);
    let tone_mix = 0.10 + tone * 0.45 + motion * 0.05;
    let wet_shape = lerp(lp_out, state.hold, tone_mix).tanh() * (0.92 - crush * 0.10);
    // The raw slice only reaches the output while that slice is playing, so a
    // new event cannot step the signal the way a fixed wet blend would.
    let direct = (0.12 + size * 0.18) * event_gain;
    let lofi = lerp(wet_shape, crushed_input.tanh(), direct);

    // The crush path is the *slice*: it fades in and out around each event and
    // leaves a light texture between them, so the mode stutters instead of
    // running the whole signal through a static downsampler.
    let wet_target = mix * event_gain.max(IDLE_CRUSH);
    let glide = 1.0 - (-1.0 / (sample_rate * 0.008)).exp();
    state.wet_amount += (wet_target - state.wet_amount) * glide;
    lerp(input, lofi, state.wet_amount)
}

#[inline]
fn hash(seed: f32) -> f32 {
    (seed * 1_337.0 + 0.123).fract().abs()
}
