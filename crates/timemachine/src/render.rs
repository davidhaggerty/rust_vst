//! TimeMachine side of the render harness: which modes exist and how to
//! render one. The stimuli, feature analysis, tolerances, and golden-file
//! IO live in `pedal_shared::render`. Regenerate the goldens (debug
//! profile, same as the tests run) with:
//! `cargo run -p timemachine --bin render_goldens`

use std::collections::BTreeMap;
use std::path::PathBuf;

use pedal_shared::render::{self, Features};

use crate::{TimeMachine, TimeMode};

/// Stable map key for a mode: label, lowercased, spaces to underscores
/// (`Ping-Pong` stays `ping-pong`).
pub fn mode_key(mode: TimeMode) -> String {
    mode.label().to_lowercase().replace(' ', "_")
}

/// Every mode key, in enum order.
pub fn mode_keys() -> Vec<String> {
    TimeMode::all().iter().map(|&mode| mode_key(mode)).collect()
}

/// Render one mode's output for a stimulus (tail window appended), at fixed
/// default settings — the offline entry point the golden test and the
/// `render_goldens` bin share. Stereo modes render as a dual-mono frame
/// pair and keep the left side.
pub fn render_mode(mode: TimeMode, input: &[f32]) -> Vec<f32> {
    let mut machine = box_at(render::SAMPLE_RATE);
    render::stimulus_with_tail(input)
        .into_iter()
        .map(|sample| {
            if mode.is_stereo() {
                let (left, _) = machine.process_stereo(mode, sample, sample);
                left
            } else {
                machine.wet(mode, sample, 0)
            }
        })
        .collect()
}

/// `render_all` callback: mode key → rendered output.
pub fn render_keyed(mode_key: &str, input: &[f32]) -> Vec<f32> {
    let mode = TimeMode::all()
        .into_iter()
        .find(|mode| self::mode_key(*mode) == mode_key)
        .unwrap_or_else(|| panic!("unknown mode key: {mode_key}"));
    render_mode(mode, input)
}

/// Render every (mode, signal) pair at fixed settings.
pub fn render_all_modes() -> BTreeMap<String, Features> {
    render::render_all(&mode_keys(), render_keyed)
}

/// Where TimeMachine's committed goldens live.
pub fn golden_path() -> PathBuf {
    render::golden_path(env!("CARGO_MANIFEST_DIR"))
}

/// A box at `sample_rate` with fresh per-channel state — the offline
/// measurement entry point (`crates/dsp_audit`), which drives rates the golden
/// harness never uses.
pub fn box_at(sample_rate: f32) -> TimeMachine {
    TimeMachine {
        sample_rate,
        channels: crate::fresh_channels(sample_rate),
        dual: crate::stages::dual::State::new(sample_rate),
        pong: crate::stages::pong::State::new(sample_rate),
        ..TimeMachine::default()
    }
}

/// One stereo frame routed the way `Plugin::process` routes it: the stereo-pair
/// modes take the paired path, everything else runs per channel.
pub fn render_frame(box_: &mut TimeMachine, mode: TimeMode, left: f32, right: f32) -> (f32, f32) {
    let changed = box_.last_mode != mode;
    let frame = {
        if mode.is_stereo() {
            box_.process_stereo(mode, left, right)
        } else {
            let mut wet = box_.begin_frame(mode);
            (wet(left, 0), wet(right, 1))
        }
    };
    box_.transition.apply(changed, frame, box_.sample_rate)
}
