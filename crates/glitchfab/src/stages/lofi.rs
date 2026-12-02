use pedal_shared::{lerp, quantize, tone_to_cutoff, wrap_phase, CachedOnePoleLP};

pub(crate) const DEFAULT_MIX: f32 = 0.42;
pub(crate) const DEFAULT_MODE_TAPE: bool = true;

pub(crate) struct State {
    pub(crate) hold: f32,
    pub(crate) phase: f32,
    pub(crate) downsample_counter: f32,
    pub(crate) lp: CachedOnePoleLP,
    pub(crate) noise: f32,
}

impl Default for State {
    fn default() -> Self {
        Self {
            hold: 0.0,
            phase: 0.0,
            downsample_counter: 0.0,
            lp: CachedOnePoleLP::new(),
            noise: 0.19,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Params {
    pub(crate) crush: f32,
    pub(crate) tone: f32,
    pub(crate) mix: f32,
    pub(crate) mode_tape: bool,
}

pub(crate) fn process(input: f32, state: &mut State, sample_rate: f32, params: Params) -> f32 {
    let crush = params.crush.clamp(0.0, 1.0);
    let tone = params.tone.clamp(0.0, 1.0);
    let mix = params.mix.clamp(0.0, 1.0);
    let sample_rate = sample_rate.max(1.0);

    let wobble_hz = if params.mode_tape { 0.08 + crush * 2.5 } else { 0.03 + crush * 1.0 };
    state.phase = wrap_phase(state.phase + std::f32::consts::TAU * wobble_hz / sample_rate);
    let wow = state.phase.sin() * (0.03 + crush * 0.12);

    let bits =
        if params.mode_tape { 13.0 - crush * 8.5 } else { 16.0 - crush * 12.5 }.clamp(3.0, 16.0);
    let downsample = (1.0 + crush * 90.0 + wow.abs() * 40.0).round().clamp(1.0, 180.0);
    state.downsample_counter += 1.0;
    if state.downsample_counter >= downsample {
        state.downsample_counter = 0.0;
        state.noise = hash(state.noise);
        let noise = (state.noise * 2.0 - 1.0) * (0.003 + crush * 0.028);
        let saturator = if params.mode_tape { (input * 1.4).tanh() * 0.82 } else { input };
        let wow_gain = 1.0 + wow;
        state.hold = quantize((saturator * wow_gain + noise).clamp(-1.2, 1.2), bits);
    }

    let cutoff = if params.mode_tape {
        tone_to_cutoff(tone * 0.8, 700.0, 8_200.0)
    } else {
        tone_to_cutoff(tone, 1_200.0, 11_500.0)
    };
    let lp_out = state.lp.process(state.hold, cutoff, sample_rate);
    let wet = if params.mode_tape { (lp_out * 0.88 + state.hold * 0.12).tanh() } else { lp_out };
    lerp(input, wet, mix)
}

#[inline]
fn hash(seed: f32) -> f32 {
    (seed * 1_103.0 + 0.31).fract().abs()
}
