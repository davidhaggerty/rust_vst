//! Stereo-to-mono collapse stage.
//!
//! Blends the stereo signal toward its mono sum. `fold` 0 = untouched
//! stereo; `fold` 1 = both channels carry (L+R)/2 — the classic
//! mono-compatibility check and PA-safe utility.

use pedal_shared::lerp;

pub const DEFAULT_FOLD: f32 = 0.7;

/// Per-channel state (stateless; kept for the stage convention).
#[derive(Clone, Default)]
pub struct State {}

/// Immutable per-sample parameters.
pub struct Params {
    /// Fold amount 0..1.
    pub fold: f32,
}

/// Process one stereo sample, returning `(left_out, right_out)`.
pub fn process(l_in: f32, r_in: f32, _state: &mut State, params: &Params) -> (f32, f32) {
    let mono = (l_in + r_in) * 0.5;
    let fold = params.fold.clamp(0.0, 1.0);
    (lerp(l_in, mono, fold), lerp(r_in, mono, fold))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_fold_is_passthrough() {
        let mut state = State::default();
        let (l, r) = process(0.6, 0.2, &mut state, &Params { fold: 0.0 });
        assert!((l - 0.6).abs() < 1e-5 && (r - 0.2).abs() < 1e-5, "identity, got {l} {r}");
    }

    #[test]
    fn full_fold_is_mono() {
        let mut state = State::default();
        let (l, r) = process(0.6, 0.2, &mut state, &Params { fold: 1.0 });
        let mono = 0.4;
        assert!((l - mono).abs() < 1e-5 && (r - mono).abs() < 1e-5, "mono sum, got {l} {r}");
    }
}
