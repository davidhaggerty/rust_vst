//! 8-bit bitcrusher stage.
//!
//! Two classic lo-fi degradations, both built from the shared primitives:
//!
//! - **Bit depth**: the signal is quantized onto `2^bits` steps
//!   (`pedal_shared::quantize`), turning smooth waves into staircases.
//! - **Sample-rate reduction**: the quantized value is only refreshed every
//!   `downsample` samples (sample-and-hold), which aliases the high end down
//!   into digital chirps — the crunchy "8-bit" signature.
//!
//! Overs at full scale either hard-clip or fold back (`foldback_clip`), and
//! a wet tone filter keeps the top end from getting harsh.

use nice_plug::prelude::Enum;
use pedal_shared::{foldback_clip, hard_clip, lerp, one_pole_lp, quantize};

pub const DEFAULT_BITS: f32 = 8.0;
pub const DEFAULT_RATE: f32 = 0.3;
pub const DEFAULT_MIX: f32 = 1.0;

/// What happens to overs at full scale.
#[derive(Enum, Clone, Copy, PartialEq, Eq, Debug)]
pub enum OverMode {
    #[id = "clip"]
    Clip,
    #[id = "fold"]
    Fold,
}

/// Per-channel crusher state.
#[derive(Clone)]
pub struct State {
    /// Current held output value (sample-and-hold for rate reduction).
    pub held: f32,
    /// Samples until the next refresh.
    pub counter: f32,
    /// Tone-filter state on the wet path.
    pub wet_filter: f32,
}

impl Default for State {
    fn default() -> Self {
        Self { held: 0.0, counter: 0.0, wet_filter: 0.0 }
    }
}

/// Immutable per-sample parameters.
pub struct Params {
    /// Bit depth 1..16.
    pub bits: f32,
    /// Downsample factor (1..64), from the 0..1 rate knob.
    pub downsample: f32,
    /// Overs handling.
    pub over: OverMode,
    /// Wet-path low-pass tone 0..1 (1 = bright).
    pub tone: f32,
    /// Dry/wet blend 0..1.
    pub mix: f32,
}

/// Map the 0..1 rate knob to a downsample factor (1..64).
pub fn rate_to_downsample(rate: f32) -> f32 {
    lerp(1.0, 64.0, rate.clamp(0.0, 1.0)).round()
}

/// Process one sample.
pub fn process(input: f32, state: &mut State, params: &Params, sample_rate: f32) -> f32 {
    let sr = sample_rate.max(1.0);

    // Sample-and-hold refresh.
    state.counter -= 1.0;
    if state.counter <= 0.0 {
        state.held = quantize(input, params.bits);
        let factor = params.downsample.clamp(1.0, 64.0);
        state.counter = factor;
    }
    let mut wet = state.held;

    // Overs handling (applied to the quantized signal at full scale).
    wet = match params.over {
        OverMode::Clip => hard_clip(wet, 1.0),
        OverMode::Fold => foldback_clip(wet, 1.0),
    };

    // Tone filter.
    let cutoff_hz = 500.0 + params.tone * 15_000.0;
    state.wet_filter = one_pole_lp(wet, state.wet_filter, cutoff_hz, sr);
    wet = state.wet_filter;

    // Dry/wet mix; the dry path is unquantized so mixes add body.
    wet * params.mix.clamp(0.0, 1.0) + input * (1.0 - params.mix.clamp(0.0, 1.0))
}
