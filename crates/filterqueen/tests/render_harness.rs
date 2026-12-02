//! The golden gate: re-render every mode × signal, compare the feature set
//! against `tests/golden/features.json` within tolerance, and prove the
//! harness is deterministic. A DSP regression shows up here as a named
//! feature drifting, not as a mystery sound in someone's DAW.
//!
//! Goldens are stale or missing? Regenerate with (debug profile):
//! `cargo run -p filterqueen --bin filterqueen_goldens`

use filterqueen::render::{golden_path, render_all_modes};
use pedal_shared::render as harness;

#[test]
fn renders_are_deterministic() {
    let first = render_all_modes();
    let second = render_all_modes();
    assert_eq!(first, second, "two identical runs disagreed");
}

#[test]
fn features_match_goldens() {
    let path = golden_path();
    let golden = harness::load_golden(&path).unwrap_or_else(|error| panic!("{error}"));
    let problems = harness::golden_problems(&golden, &render_all_modes());
    assert!(
        problems.is_empty(),
        "feature drift vs golden ({} problems):\n  {}",
        problems.len(),
        problems.join("\n  ")
    );
}
