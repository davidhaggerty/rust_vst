use pedal_shared::{hard_clip, lerp, one_pole_hp, one_pole_lp, smoothstep, tone_to_cutoff};

pub(crate) const DEFAULT_TONE: f32 = 0.50;
pub(crate) const DEFAULT_GATE: f32 = 0.35;
pub(crate) const DEFAULT_OCTAVE: f32 = 0.25;
pub(crate) const DEFAULT_MODE_VELCRO: bool = false;

#[derive(Clone, Copy, Default)]
pub(crate) struct State {
    pub(crate) lp: f32,
    pub(crate) env: f32,
    /// Output DC-blocker memory (the pedal's output coupling cap).
    pub(crate) dc_in: f32,
    pub(crate) dc_out: f32,
}

#[derive(Clone, Copy)]
pub(crate) struct Params {
    pub(crate) tone: f32,
    pub(crate) level: f32,
    pub(crate) gate: f32,
    pub(crate) octave: f32,
    pub(crate) mode_velcro: bool,
}

pub(crate) fn process(input: f32, state: &mut State, sample_rate: f32, params: Params) -> f32 {
    let amount = params.level.clamp(0.0, 1.0);
    let drive = 1.0 + amount * 36.0;
    let pre = (input * drive).clamp(-1.8, 1.8);
    let decay = 0.990_f32.powf(48000.0 / sample_rate.max(1.0));
    state.env = state.env * decay + (1.0 - decay) * pre.abs();
    let gate_threshold = 0.02 + params.gate * 0.22;
    let gate_gain = smoothstep(gate_threshold * 0.8, gate_threshold * 1.2, state.env);
    let soft = pre.tanh();
    let square = pre.signum();
    let square_mix = 0.25 + amount * 0.70;
    let mut fuzz = soft * (1.0 - square_mix) + square * square_mix;
    if params.mode_velcro {
        fuzz = hard_clip(fuzz * 1.6, 0.42) * gate_gain.powf(1.8);
    } else {
        fuzz *= gate_gain;
    }
    let oct = (pre.abs() * (1.0 + amount * 2.2)).tanh();
    fuzz = lerp(fuzz, oct, params.octave * 0.85);
    let cut = tone_to_cutoff(params.tone, 320.0, 11_500.0);
    state.lp = one_pole_lp(fuzz, state.lp, cut, sample_rate);
    let bright = fuzz - state.lp;
    let shaped = state.lp * (0.75 - params.tone * 0.30) + bright * (0.35 + params.tone * 1.15);
    let comp = 1.0 / (1.0 + amount * 0.75);
    let mixed = lerp(input, shaped * comp, amount);
    // The octave blend is a rectified (unipolar) signal, so the stage carries
    // DC — about -29 dBFS at the default knobs, which eats headroom and thumps
    // the output. A real pedal's output coupling cap blocks it; so does this.
    one_pole_hp(mixed, &mut state.dc_in, &mut state.dc_out, 15.0, sample_rate)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_carries_no_dc() {
        // The octave blend rectifies the signal, so without the output
        // coupling cap the stage sits about -29 dBFS off-centre — which eats
        // headroom and thumps when the pedal is bypassed.
        let sr = 48_000.0;
        let params = Params {
            tone: DEFAULT_TONE,
            level: 0.5,
            gate: DEFAULT_GATE,
            octave: DEFAULT_OCTAVE,
            mode_velcro: DEFAULT_MODE_VELCRO,
        };
        let mut state = State::default();
        let n = 48_000;
        let mut sum = 0.0f32;
        for i in 0..n {
            let input = 0.5 * (std::f32::consts::TAU * 220.0 * i as f32 / sr).sin();
            sum += process(input, &mut state, sr, params);
        }
        let mean = sum / n as f32;
        assert!(mean.abs() < 0.005, "fuzz output sits {mean} off centre");
    }

    #[test]
    fn octave_up_is_still_heard() {
        // The DC blocker sits after the octave blend; it must not have eaten
        // the octave-up content the mode is named for.
        let sr = 48_000.0;
        let params = Params {
            tone: DEFAULT_TONE,
            level: 0.5,
            gate: DEFAULT_GATE,
            octave: 1.0,
            mode_velcro: false,
        };
        let mut state = State::default();
        let mut energy = 0.0f32;
        for i in 0..48_000 {
            let input = 0.5 * (std::f32::consts::TAU * 220.0 * i as f32 / sr).sin();
            let out = process(input, &mut state, sr, params);
            energy += out * out;
        }
        assert!((energy / 48_000.0).sqrt() > 0.05, "octave blend went silent");
    }
}
