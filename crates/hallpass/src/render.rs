//! HallPass side of the render harness: which modes exist and how to
//! render one. The stimuli, feature analysis, tolerances, and golden-file
//! IO live in `pedal_shared::render`. Regenerate the goldens (debug
//! profile, same as the tests run) with:
//! `cargo run -p hallpass --bin hallpass_goldens`

use std::collections::BTreeMap;
use std::path::PathBuf;

use pedal_shared::render::{self, Features};

use crate::{HallMode, HallPass};

/// Stable map key for a mode: label, lowercased, spaces to underscores.
pub fn mode_key(mode: HallMode) -> String {
    mode.label().to_lowercase().replace(' ', "_")
}

/// Every mode key, in enum order.
pub fn mode_keys() -> Vec<String> {
    HallMode::all().iter().map(|&mode| mode_key(mode)).collect()
}

/// Render one mode's output for a stimulus (tail window appended), at fixed
/// default settings — the offline entry point the golden test and the
/// `hallpass_goldens` bin share. Reverb tails are long, so the shared
/// tail window is what gets measured.
pub fn render_mode(mode: HallMode, input: &[f32]) -> Vec<f32> {
    let sample_rate = render::SAMPLE_RATE;
    let mut hall = HallPass {
        sample_rate,
        channels: crate::fresh_channels(sample_rate),
        ..HallPass::default()
    };
    render::stimulus_with_tail(input).into_iter().map(|sample| hall.wet(mode, sample, 0)).collect()
}

/// `render_all` callback: mode key → rendered output.
pub fn render_keyed(mode_key: &str, input: &[f32]) -> Vec<f32> {
    let mode = HallMode::all()
        .into_iter()
        .find(|mode| self::mode_key(*mode) == mode_key)
        .unwrap_or_else(|| panic!("unknown mode key: {mode_key}"));
    render_mode(mode, input)
}

/// Render every (mode, signal) pair at fixed settings.
pub fn render_all_modes() -> BTreeMap<String, Features> {
    render::render_all(&mode_keys(), render_keyed)
}

/// Where HallPass's committed goldens live.
pub fn golden_path() -> PathBuf {
    render::golden_path(env!("CARGO_MANIFEST_DIR"))
}

/// A box at `sample_rate` with fresh per-channel state — the offline
/// measurement entry point (`crates/dsp_audit`), which drives rates the golden
/// harness never uses.
pub fn box_at(sample_rate: f32) -> HallPass {
    HallPass { sample_rate, channels: crate::fresh_channels(sample_rate), ..HallPass::default() }
}

/// One stereo frame routed the way `Plugin::process` routes it: left is
/// channel 0, right is channel 1.
pub fn render_frame(box_: &mut HallPass, mode: HallMode, left: f32, right: f32) -> (f32, f32) {
    let changed = box_.last_mode != mode;
    let frame = {
        let mut wet = box_.begin_frame(mode);
        (wet(left, 0), wet(right, 1))
    };
    box_.transition.apply(changed, frame, box_.sample_rate)
}
