//! Peak-following compressor stage with a soft knee and parallel mix.
//!
//! A peak envelope follower drives a static dB-domain gain curve:
//!
//! ```text
//! gr_db = smoothmax(level_db - threshold_db, knee_width)
//!         * (1 - 1/ratio)
//! ```
//!
//! `smoothmax` (`knee_width * ln(1 + exp(over / knee_width))`) gives a gentle
//! transition into compression — a proper soft knee instead of a hard corner.
//! The envelope already smooths the gain so there are no zipper artifacts, and
//! attack/release coefficients are only recomputed when the knobs move.
//!
//! The output is the classic parallel "New York" blend: compressed signal and
//! dry are mixed by the `mix` knob, with `makeup` gain applied to the
//! compressed path.

use pedal_shared::{db_to_gain, lerp, EnvelopeFollower};

pub const DEFAULT_THRESHOLD_DB: f32 = -20.0;
pub const DEFAULT_RATIO: f32 = 4.0;
pub const DEFAULT_KNEE: f32 = 0.3;
pub const DEFAULT_ATTACK: f32 = 0.3;
pub const DEFAULT_RELEASE: f32 = 0.6;
pub const DEFAULT_MAKEUP_DB: f32 = 6.0;
pub const DEFAULT_MIX: f32 = 1.0;

/// Per-channel compressor state.
#[derive(Clone)]
pub struct State {
    pub env: EnvelopeFollower,
    /// Last attack/release values so `set_times` only runs when the knobs move.
    pub last_attack_ms: f32,
    pub last_release_ms: f32,
    /// Sample rate the follower was last configured for.
    last_sample_rate: f32,
    /// Peak gain reduction this sample, in dB — read by the UI thread each
    /// frame for the needle meter.
    pub gr_db: f32,
}

impl Default for State {
    fn default() -> Self {
        Self {
            env: EnvelopeFollower::default(),
            last_attack_ms: 0.0,
            last_release_ms: 0.0,
            last_sample_rate: 0.0,
            gr_db: 0.0,
        }
    }
}

/// Immutable per-sample parameters.
pub struct Params {
    /// Threshold in dB (-60..0).
    pub threshold_db: f32,
    /// Compression ratio (1..20).
    pub ratio: f32,
    /// Soft-knee width 0..1 (0 = hard knee).
    pub knee: f32,
    /// Envelope attack in ms.
    pub attack_ms: f32,
    /// Envelope release in ms.
    pub release_ms: f32,
    /// Makeup gain in dB applied to the compressed path.
    pub makeup_db: f32,
    /// Parallel dry/compressed blend 0..1.
    pub mix: f32,
}

/// Map attack (0..1) to ms.
pub fn attack_to_ms(attack: f32) -> f32 {
    lerp(1.0, 120.0, attack.clamp(0.0, 1.0))
}

/// Map release (0..1) to ms.
pub fn release_to_ms(release: f32) -> f32 {
    lerp(20.0, 800.0, release.clamp(0.0, 1.0))
}

/// Soft-knee smooth-max in dB domain.
#[inline]
fn smooth_max(over_db: f32, knee_db: f32) -> f32 {
    if knee_db <= 0.0 {
        return over_db.max(0.0);
    }
    knee_db * (over_db / knee_db).exp().ln_1p()
}

/// Process one sample, returning `(compressed_out, gr_db)`.
pub fn process(input: f32, state: &mut State, params: &Params, sample_rate: f32) -> (f32, f32) {
    let sr = sample_rate.max(1.0);

    // Keep the follower's time constants aligned with the host sample rate
    // (coefficients are recomputed only when the sample rate actually moves).
    if (sr - state.last_sample_rate).abs() > 0.5 {
        state.env.set_sample_rate(sr);
        state.last_sample_rate = sr;
    }

    if (params.attack_ms - state.last_attack_ms).abs() > 0.5
        || (params.release_ms - state.last_release_ms).abs() > 0.5
    {
        state.env.set_times(params.attack_ms, params.release_ms);
        state.last_attack_ms = params.attack_ms;
        state.last_release_ms = params.release_ms;
    }

    let env = state.env.process(input);

    // Static gain curve in dB. `gr_db` is the *amount* of reduction (>= 0);
    // it is negated when converted to a linear gain below.
    let level_db = 20.0 * env.max(1e-6).log10();
    let over = level_db - params.threshold_db;
    let knee_db = lerp(0.5, 14.0, params.knee.clamp(0.0, 1.0));
    let gr_db = smooth_max(over, knee_db) * (1.0 - params.ratio.max(1.0).recip());

    let gr = db_to_gain(-gr_db);
    let makeup = db_to_gain(params.makeup_db);
    let comp = input * gr * makeup;

    state.gr_db = gr_db; // needle meter: 0 = untouched

    let out = comp * params.mix.clamp(0.0, 1.0) + input * (1.0 - params.mix.clamp(0.0, 1.0));
    (out, gr_db)
}
