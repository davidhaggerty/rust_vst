//! Mid/side widener stage.
//!
//! Decodes the stereo field into mid (L+R)/2 and side (L-R)/2, scales each
//! independently, and re-encodes. `width` maps to the side gain 0..2x
//! (0.5 = neutral pass-through), `center` scales the mid (mono content), so
//! the pedal can collapse to mono, widen the field, or push the center
//! forward. Perfect for stereo sources; a mono input passes through trivially.

pub const DEFAULT_CENTER: f32 = 1.0;

/// Per-channel state (stateless; kept for the stage convention).
#[derive(Clone, Default)]
pub struct State {}

/// Immutable per-sample parameters.
pub struct Params {
    /// Width 0..1 -> side gain 0..2 (0.5 = neutral).
    pub width: f32,
    /// Center 0..1 -> mid gain 0..1 (1.0 = neutral, cut-only).
    pub center: f32,
}

/// Map the width knob (0..1) to the side gain (0..2).
pub fn width_to_side_gain(width: f32) -> f32 {
    width.clamp(0.0, 1.0) * 2.0
}

/// Map the center knob (0..1) to the mid gain (0..1; 1.0 = neutral).
pub fn center_to_mid_gain(center: f32) -> f32 {
    center.clamp(0.0, 1.0)
}

/// Process one stereo sample, returning `(left_out, right_out)`.
pub fn process(l_in: f32, r_in: f32, _state: &mut State, params: &Params) -> (f32, f32) {
    let m = (l_in + r_in) * 0.5;
    let s = (l_in - r_in) * 0.5;
    let mg = center_to_mid_gain(params.center);
    let sg = width_to_side_gain(params.width);
    let l = m * mg + s * sg;
    let r = m * mg - s * sg;
    (l, r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neutral_settings_pass_through() {
        // width 0.5 -> side gain 1; center 1.0 -> mid gain 1: identity.
        let mut state = State::default();
        let (l, r) = process(0.6, 0.2, &mut state, &Params { width: 0.5, center: 1.0 });
        assert!((l - 0.6).abs() < 1e-5 && (r - 0.2).abs() < 1e-5, "identity, got {l} {r}");
    }

    #[test]
    fn width_zero_is_mono() {
        // width 0 -> side gain 0: both outputs carry only the mid.
        let mut state = State::default();
        let (l, r) = process(0.6, 0.2, &mut state, &Params { width: 0.0, center: 1.0 });
        let m = 0.4;
        assert!((l - m).abs() < 1e-5 && (r - m).abs() < 1e-5, "mono collapse, got {l} {r}");
    }

    #[test]
    fn full_width_extends_the_field() {
        // width 1 -> side gain 2: L' = M + 2S, R' = M - 2S.
        let mut state = State::default();
        let (l, r) = process(0.6, 0.2, &mut state, &Params { width: 1.0, center: 1.0 });
        // M = 0.4, S = 0.2 -> L' = 0.8, R' = 0.0
        assert!((l - 0.8).abs() < 1e-5, "L should widen to 0.8, got {l}");
        assert!((r - 0.0).abs() < 1e-5, "R should widen to 0.0, got {r}");
    }
}
