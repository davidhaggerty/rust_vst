use pedal_shared::{lerp, one_pole_lp, tone_to_cutoff};

pub(crate) const DEFAULT_BASS: f32 = 0.70;
pub(crate) const DEFAULT_SQUASH: f32 = 0.62;
pub(crate) const DEFAULT_MIX: f32 = 1.0;
pub(crate) const DEFAULT_MODE_BRUTAL: bool = true;

#[derive(Clone, Copy, Default)]
pub(crate) struct State {
    pub(crate) tone_lp: f32,
    pub(crate) bass_lp: f32,
    pub(crate) comp_env: f32,
    pub(crate) lim_env: f32,
}

#[derive(Clone, Copy)]
pub(crate) struct Params {
    pub(crate) dark: f32,
    pub(crate) bass: f32,
    pub(crate) drive: f32,
    pub(crate) squash: f32,
    pub(crate) mix: f32,
    pub(crate) mode_brutal: bool,
}

pub(crate) fn process(input: f32, state: &mut State, sample_rate: f32, params: Params) -> f32 {
    let dark = params.dark.clamp(0.0, 1.0);
    let bass = params.bass.clamp(0.0, 1.0);
    let drive = params.drive.clamp(0.0, 1.0);
    let squash = params.squash.clamp(0.0, 1.0);
    let mix = params.mix.clamp(0.0, 1.0);
    let sample_rate = sample_rate.max(1.0);

    let dark_cut = tone_to_cutoff((1.0 - dark).powf(0.75), 380.0, 10_500.0);
    state.tone_lp = one_pole_lp(input, state.tone_lp, dark_cut, sample_rate);
    let highs = input - state.tone_lp;
    let darkened = state.tone_lp + highs * (1.0 - dark * 0.9);

    let bass_cut = tone_to_cutoff(bass.powf(0.75), 45.0, 260.0);
    state.bass_lp = one_pole_lp(darkened, state.bass_lp, bass_cut, sample_rate);
    let bass_lift = state.bass_lp * (0.55 + bass * if params.mode_brutal { 3.1 } else { 2.35 });
    let thick = darkened + bass_lift;

    let drive_gain = 1.0 + drive * if params.mode_brutal { 46.0 } else { 30.0 };
    let sat = (thick * drive_gain).tanh();
    let sat = lerp(sat, (sat * 1.25).atan() * (2.0 / std::f32::consts::PI), 0.35 + squash * 0.4);

    let detector = sat.abs();
    let attack = 0.005 + squash * 0.08;
    let release = 0.0007 + (1.0 - squash) * 0.004;
    let env_coeff = if detector > state.comp_env { attack } else { release };
    let env_coeff = 1.0 - (1.0 - env_coeff).powf(48000.0 / sample_rate);
    state.comp_env += (detector - state.comp_env) * env_coeff;

    let threshold = 0.44 - squash * if params.mode_brutal { 0.30 } else { 0.24 };
    let ratio = 2.6 + squash * if params.mode_brutal { 14.0 } else { 9.0 };
    let comp_gain = if state.comp_env > threshold {
        let over = state.comp_env - threshold;
        let compressed = threshold + over / ratio;
        compressed / state.comp_env.max(1e-6)
    } else {
        1.0
    };
    let compressed = sat * comp_gain;

    let limit = if params.mode_brutal { 0.70 } else { 0.80 };
    let lim_release: f32 = if params.mode_brutal { 0.9965 } else { 0.995 };
    state.lim_env *= lim_release.powf(48000.0 / sample_rate);
    if compressed.abs() > state.lim_env {
        state.lim_env = compressed.abs();
    }
    let lim_gain = if state.lim_env > limit { limit / state.lim_env.max(1e-6) } else { 1.0 };
    let limited = compressed * lim_gain;

    lerp(input, limited, mix)
}
