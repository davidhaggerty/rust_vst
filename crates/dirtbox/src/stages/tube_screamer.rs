//! Tube Screamer-style gain stage: trim lows before clipping, asymmetric
//! soft clip, tone lowpass, DC-block. Ported from the `tube-screamer` crate
//! (preserved at tag `pedals-v0.1-nine-boxes`), whose DSP walkthrough comments
//! are kept intact here.

/// One-pole lowpass filter. `state` holds the last output sample.
#[derive(Clone, Copy)]
struct OnePoleLowpass {
    coefficient: f32,
    state: f32,
}

impl OnePoleLowpass {
    fn new() -> Self {
        Self { coefficient: 1.0, state: 0.0 }
    }

    /// Recompute the smoothing coefficient for a new cutoff frequency.
    fn set_cutoff(&mut self, cutoff: f32, sample_rate: f32) {
        self.coefficient = (std::f32::consts::TAU * cutoff / sample_rate).min(0.95);
    }

    fn process(&mut self, input: f32) -> f32 {
        self.state += self.coefficient * (input - self.state);
        self.state
    }
}

/// A highpass built from the same lowpass: output = input - lowpassed.
#[derive(Clone, Copy)]
struct OnePoleHighpass {
    lp: OnePoleLowpass,
}

impl OnePoleHighpass {
    fn new() -> Self {
        Self { lp: OnePoleLowpass::new() }
    }

    fn set_cutoff(&mut self, cutoff: f32, sample_rate: f32) {
        self.lp.set_cutoff(cutoff, sample_rate);
    }

    fn process(&mut self, input: f32) -> f32 {
        input - self.lp.process(input)
    }
}

/// Slightly asymmetric soft clipper. The `ASYM * x * x` term makes positive
/// halves bend harder than negative halves — that asymmetry is where some of
/// the warm even-order harmonics come from. It also creates DC, which the
/// output highpass cleans up.
fn soft_clip(x: f32) -> f32 {
    const ASYM: f32 = 0.15;
    (x + ASYM * x * x).tanh()
}

#[derive(Clone, Copy)]
pub(crate) struct State {
    /// Trims low end *before* clipping like the real TS gain stage (that's the
    /// classic tight-but-thin TS midrange hump).
    input_hp: OnePoleHighpass,
    tone_lp: OnePoleLowpass,
    /// Removes the DC offset the asymmetric clipper creates.
    output_hp: OnePoleHighpass,
}

impl Default for State {
    fn default() -> Self {
        Self {
            input_hp: OnePoleHighpass::new(),
            tone_lp: OnePoleLowpass::new(),
            output_hp: OnePoleHighpass::new(),
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Params {
    /// Amount of gain pushing into the clipper: 0 = clean boost, 1 = full roar.
    pub(crate) drive: f32,
    /// Lowpass cutoff after the clipper: 0 = dark, 1 = bright.
    pub(crate) tone: f32,
    /// Output makeup gain (linear), applied after the DC-block highpass.
    pub(crate) level: f32,
}

/// Set the fixed cutoffs (input trim 720 Hz, output DC block 30 Hz). The
/// tone lowpass is retuned every sample from the `tone` knob instead.
pub(crate) fn prepare(state: &mut State, sample_rate: f32) {
    state.input_hp.set_cutoff(720.0, sample_rate);
    state.output_hp.set_cutoff(30.0, sample_rate);
}

pub(crate) fn process(input: f32, state: &mut State, sample_rate: f32, params: Params) -> f32 {
    // Drive knob maps to 1x..50x gain. Guitar is quiet (~0.2 peak), so a
    // lot of this gain just pushes the signal into the tanh curve.
    let gain = 1.0 + params.drive * 49.0;
    let hot = gain * state.input_hp.process(input);

    let clipped = soft_clip(hot);

    // Tone: one-pole lowpass, cutoff swept 800 Hz .. 12 kHz exponentially.
    // (Exponential = each equal knob step sounds like an equal pitch change.)
    state.tone_lp.set_cutoff(800.0 * 15.0f32.powf(params.tone), sample_rate);
    let toned = state.tone_lp.process(clipped);

    // Level makeup + DC removal.
    params.level * state.output_hp.process(toned)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prepared_state() -> State {
        let mut state = State::default();
        prepare(&mut state, 48_000.0);
        state
    }

    #[test]
    fn output_stays_bounded() {
        let mut state = prepared_state();
        for _ in 0..48_000 {
            let out = process(
                0.8f32.sin(),
                &mut state,
                48_000.0,
                Params { drive: 1.0, tone: 1.0, level: 2.0 },
            );
            assert!(out.abs() <= 2.1, "output ran away: {out}");
        }
    }

    #[test]
    fn clipping_adds_harmonics() {
        let mut state = prepared_state();
        // Feed a loud sine with drive maxed; clipping mangles the waveshape,
        // so output should differ a lot from the input.
        let mut max_diff = 0.0f32;
        for i in 0..4_800 {
            let x = 0.9 * (std::f32::consts::TAU * 220.0 * i as f32 / 48_000.0).sin();
            let out =
                process(x, &mut state, 48_000.0, Params { drive: 1.0, tone: 0.5, level: 1.0 });
            max_diff = max_diff.max((out - x).abs());
        }
        assert!(max_diff > 0.1, "expected distortion, got near-unity");
    }

    #[test]
    fn dc_block_removes_offset() {
        // The asymmetric clipper leans positive; after the 30 Hz highpass the
        // steady-state output must sit near zero DC.
        let mut state = prepared_state();
        let mut sum = 0.0f32;
        let n = 48_000;
        for i in 0..n {
            let x = 0.9 * (std::f32::consts::TAU * 220.0 * i as f32 / 48_000.0).sin();
            sum += process(x, &mut state, 48_000.0, Params { drive: 1.0, tone: 0.5, level: 1.0 });
        }
        let dc = sum / n as f32;
        assert!(dc.abs() < 0.01, "DC offset leaked through: {dc}");
    }
}
