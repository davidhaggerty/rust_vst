//! The parameter-surface audit every pedal runs in its own tests.
//!
//! This exists because of a bug that code review could not see and a
//! screenshot could: `FloatRange::Skewed` takes the exponent itself, not an
//! argument for `FloatRange::skew_factor`. Three pedals passed a bare
//! negative, which inverts the curve. The default's normalized value came out
//! at 8.2, the editor clamped it to 1.0, and every position under the pointer
//! rendered as the top of the range — while the stored value and the DSP were
//! perfectly correct.
//!
//! Asserting the invariants here means the whole catalog is checked by
//! `cargo test --workspace`, not just the pedal someone happened to open.

use nice_plug::prelude::*;

/// Positions sampled across a parameter's travel when checking readouts.
const PROBE_POSITIONS: [f32; 5] = [0.0, 0.25, 0.5, 0.75, 1.0];

/// Tolerance, in normalized units, for a value that survives print-then-parse.
///
/// A readout rounds what it prints, so a param with few steps cannot come back
/// bit-exact; anything a knob can show has to land inside one step.
const ROUND_TRIP_TOLERANCE: f32 = 0.02;

/// Assert the invariants a parameter surface has to hold at its defaults.
///
/// Checks, per parameter:
///
/// - the default's normalized value is finite and inside `0..=1`
/// - the default renders as something non-empty
/// - the five probe positions do not all render identically, so the travel is
///   visible to whoever is looking at the knob
/// - what the plugin prints parses back to the value it printed it for, so a
///   host that round-trips through the string does not jump the knob
///
/// Every violation is collected before failing, so one run reports the whole
/// surface instead of the first offender.
///
/// # Panics
///
/// Panics with the id, name and problem of every parameter that fails.
pub fn assert_params_are_honest<P: Params>(params: &P) {
    let entries = params.param_map();
    assert!(!entries.is_empty(), "the parameter map is empty, so nothing was audited");

    let mut violations: Vec<String> = Vec::new();
    for (id, param, path) in entries {
        // Safety: `param_map` hands out pointers into `params`, which outlives
        // this loop, and nothing here mutates a parameter.
        unsafe {
            let name = param.name();
            let label = if path.is_empty() {
                format!("{id} ({name})")
            } else {
                format!("{id} ({name}, {path})")
            };

            let normalized = param.modulated_normalized_value();
            if !normalized.is_finite() || !(0.0..=1.0).contains(&normalized) {
                violations.push(format!(
                    "{label}: normalized value {normalized} at defaults is outside 0..=1 — \
                     an inverted range curve clamps here"
                ));
            }

            let shown = param.normalized_value_to_string(normalized, true);
            if shown.trim().is_empty() {
                violations.push(format!("{label}: the default renders as an empty string"));
            }

            let rendered: Vec<String> = PROBE_POSITIONS
                .iter()
                .map(|position| param.normalized_value_to_string(*position, true))
                .collect();
            if !rendered.windows(2).any(|pair| pair[0] != pair[1]) {
                violations.push(format!(
                    "{label}: every position renders as {shown:?}, so the travel is not visible"
                ));
            }

            if let Some(parsed) = param.string_to_normalized_value(&shown) {
                if (parsed - normalized).abs() >= ROUND_TRIP_TOLERANCE {
                    violations.push(format!(
                        "{label}: printing the default gives {shown:?}, which parses back to \
                         {parsed} instead of {normalized} — display and parser disagree"
                    ));
                }
            }
        }
    }

    assert!(
        violations.is_empty(),
        "{} parameter(s) lie about their range:\n  {}",
        violations.len(),
        violations.join("\n  ")
    );
}
