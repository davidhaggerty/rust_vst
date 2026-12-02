//! Shared DSP helpers, egui widgets, and theme palettes for the pedal plugins.
//!
//! Each pedal crate depends on this crate and pulls in the modules it needs:
//!
//! ```
//! use pedal_shared::{dsp, ui};
//! ```
//!
//! - [`dsp`] holds the consolidated, allocation-free DSP primitives (filters,
//!   math, safety limiter, `CachedOnePoleLP`, …).
//! - [`ui`] holds the shared egui widgets (the arc [`draw_knob`](ui::draw_knob),
//!   toggle buttons, status chips, power lamp, group panel) and the per-pedal
//!   [`Palette`](ui::Palette) theme system.
//! - [`render`] holds the render-harness signals, feature analysis, and
//!   golden-file IO shared by the multi-effect boxes.
//! - [`scenery`] paints the procedural backgrounds (desert dusk, synthwave
//!   grid, deep space, …) that sit behind each box's controls.
//! - [`meter`] carries block peaks from the audio thread to the editor's level
//!   bar without locks or allocation.

pub mod dsp;
pub mod editor;
pub mod param_audit;
pub mod render;
pub mod scenery;
pub mod sync;
pub mod ui;
pub mod units;

// Re-export the DSP primitives at the crate root so call sites can write
// `use pedal_shared::{lerp, one_pole_lp};` without a `dsp::` prefix. The UI
// module is deliberately kept under `ui::` since its names (`draw_knob`, …)
// are more numerous and benefit from namespacing.
pub use dsp::*;

#[cfg(test)]
mod tests {
    /// egui 0.37 shipped `default = []`: the embeddable fonts live behind the
    /// `default_fonts` feature, and `nice-plug-egui` depends on egui with
    /// `default-features = false`. If the feature is dropped from this crate's
    /// manifest the atlas silently ends up with no glyphs, and every editor
    /// renders its labels as tofu boxes — a failure you can only see by
    /// opening a plugin window. This keeps it in `cargo test`.
    #[test]
    fn default_fonts_are_embedded() {
        use egui::FontFamily;

        let fonts = egui::FontDefinitions::default();
        assert!(
            !fonts.font_data.is_empty(),
            "egui was built without the `default_fonts` feature: every glyph will render as a tofu box"
        );
        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            let stack = fonts
                .families
                .get(&family)
                .unwrap_or_else(|| panic!("no font stack for {family:?}"));
            assert!(!stack.is_empty(), "{family:?} resolves to an empty font stack");
        }
    }

    /// The manifest check above passes as soon as the feature is on; this one
    /// goes through a real `egui::Context` and the same `FontId` the knob
    /// painter uses, so it fails if the glyphs never reach the atlas.
    #[test]
    fn editor_labels_have_real_glyphs() {
        // The atlas only exists after a frame, so run one empty pass first.
        // This is then the same `Context`-owned atlas the editor draws from.
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(320.0, 240.0),
            )),
            ..Default::default()
        };
        ctx.run_ui(input, |_ui| {}).drop_without_applying_deltas();

        let label_font = egui::FontId::proportional(10.5);
        let value_font = egui::FontId::proportional(9.5);

        ctx.fonts_mut(|fonts| {
            // A knob label and its readout, as `ui::draw_knob` draws them.
            for (font, text) in
                [(&label_font, "Amount"), (&value_font, "120 Hz"), (&value_font, "-6.0 dB")]
            {
                assert!(
                    fonts.has_glyphs(font, text),
                    "{text:?} does not rasterize in {:?}: the editor would draw tofu boxes",
                    font.family
                );
            }
        });
    }
}
