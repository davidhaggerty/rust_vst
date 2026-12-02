//! Shared editor header and parameter previews. These widgets read controls,
//! not the audio stream, and do not schedule an idle repaint loop.

use crate::editor::egui::{self, Color32, RichText, Stroke};
use nice_plug::prelude::{BoolParam, Enum, EnumParam, ParamSetter};

/// A small illustration of a setting, not a signal measurement.
pub enum Preview<'a> {
    /// Configured dry/wet mix, before bypass.
    Mix(f32),
    /// Free delay time in milliseconds, or a synced note with no host BPM assumed.
    Timing { milliseconds: Option<f32>, label: &'a str },
    /// Programmed step states. No playhead is implied.
    Steps(&'a [bool]),
    /// Width knob position. Does not represent measured stereo correlation.
    Width(f32),
}

/// Common readout and bypass position, shared by every box.
pub fn draw_header_controls(
    ui: &mut egui::Ui,
    setter: &ParamSetter,
    bypass: &BoolParam,
    preview: Preview<'_>,
    accent: Color32,
) {
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let bypassed = bypass.value();
        let state = if bypassed { "BYPASSED" } else { "ENGAGED" };
        let fill = if bypassed { Color32::from_rgb(35, 37, 49) } else { accent };
        let ink = if bypassed { Color32::WHITE } else { Color32::from_rgb(14, 16, 24) };
        let button = egui::Button::new(RichText::new(state).size(11.0).strong().color(ink))
            .fill(fill)
            .stroke(Stroke::new(1.0, accent))
            .corner_radius(8.0);
        let response = ui.add_sized([96.0, 30.0], button).on_hover_text(if bypassed {
            "Click to engage the effect"
        } else {
            "Click to bypass the effect"
        });
        if response.clicked() {
            setter.begin_set_parameter(bypass);
            setter.set_parameter(bypass, !bypassed);
            setter.end_set_parameter(bypass);
        }
        ui.add_space(4.0);
        draw_preview(ui, preview, accent);
    });
}

fn draw_preview(ui: &mut egui::Ui, preview: Preview<'_>, accent: Color32) {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(188.0, 47.0), egui::Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 8.0, Color32::from_rgb(15, 17, 27));
    painter.rect_stroke(
        rect,
        8.0,
        Stroke::new(1.0, accent.gamma_multiply(0.6)),
        egui::StrokeKind::Inside,
    );
    let body = rect.shrink2(egui::vec2(10.0, 6.0));
    let track = egui::Rect::from_min_max(
        egui::pos2(body.left(), body.bottom() - 11.0),
        body.right_bottom(),
    );

    let (title, value, hint) = match preview {
        Preview::Mix(mix) => {
            let wet = mix.clamp(0.0, 1.0);
            // Two connected paths rather than a bar that reads like a meter.
            let center = track.center().y;
            for (name, y, weight) in [("D", center - 4.0, 1.0 - wet), ("W", center + 4.0, wet)] {
                let color = if name == "W" { accent } else { Color32::from_rgb(151, 172, 201) };
                let start = egui::pos2(track.left() + 14.0, y);
                let join = egui::pos2(track.right() - 5.0, center);
                painter.text(
                    egui::pos2(track.left(), y),
                    egui::Align2::LEFT_CENTER,
                    name,
                    egui::FontId::monospace(8.0),
                    color,
                );
                painter.add(egui::Shape::line(
                    vec![start, egui::pos2(join.x - 14.0, y), join],
                    Stroke::new(1.0 + 2.0 * weight, color.gamma_multiply(0.4 + 0.6 * weight)),
                ));
                painter.circle_filled(join, 2.5, Color32::WHITE);
            }
            (
                "BLEND",
                format!("{:.0}% wet", wet * 100.0),
                "Dry and wet paths. This shows the mix setting, not signal level.",
            )
        }
        Preview::Timing { milliseconds, label } => {
            painter.hline(
                track.x_range(),
                track.center().y,
                Stroke::new(1.0, Color32::from_rgb(69, 75, 95)),
            );
            let ticks = 9;
            for i in 0..ticks {
                let x = track.left() + (i as f32 + 0.5) * track.width() / ticks as f32;
                painter.circle_filled(
                    egui::pos2(x, track.center().y),
                    1.5,
                    accent.gamma_multiply(0.65),
                );
            }
            if let Some(ms) = milliseconds {
                // Fixed 0–2 s scale, so changing the knob moves the marker.
                let x = egui::lerp(track.shrink(3.0).x_range(), (ms / 2000.0).clamp(0.0, 1.0));
                painter.circle_filled(egui::pos2(x, track.center().y), 4.0, accent);
            }
            (
                "TIME",
                label.to_owned(),
                "Time setting, not a live echo display. Free time uses a 0–2 s scale.",
            )
        }
        Preview::Width(width) => {
            let width = width.clamp(0.0, 1.0);
            let center = track.center();
            let spread = width * (track.width() * 0.5 - 5.0);
            painter.hline(
                track.x_range(),
                center.y,
                Stroke::new(1.0, Color32::from_rgb(69, 75, 95)),
            );
            painter.vline(center.x, track.y_range(), Stroke::new(1.0, accent.gamma_multiply(0.65)));
            for side in [-1.0, 1.0] {
                painter.circle_filled(center + egui::vec2(side * spread, 0.0), 4.0, accent);
            }
            (
                "WIDTH",
                format!("{:.0}%", width * 100.0),
                "Width knob position, not measured stereo separation.",
            )
        }
        Preview::Steps(steps) => {
            let width = track.width() / steps.len().max(1) as f32;
            for (i, on) in steps.iter().enumerate() {
                let x = track.left() + i as f32 * width;
                let step = egui::Rect::from_min_size(
                    egui::pos2(x, track.top()),
                    egui::vec2((width - 3.0).max(1.0), track.height()),
                );
                painter.rect_filled(
                    step,
                    2.0,
                    if *on { accent } else { Color32::from_rgb(51, 57, 74) },
                );
            }
            (
                "STEP GATE",
                format!("{} steps", steps.len()),
                "Programmed gate pattern, not a playback cursor.",
            )
        }
    };
    painter.text(
        body.left_top(),
        egui::Align2::LEFT_TOP,
        title,
        egui::FontId::monospace(10.0),
        accent,
    );
    painter.text(
        body.right_top(),
        egui::Align2::RIGHT_TOP,
        value,
        egui::FontId::proportional(12.0),
        Color32::WHITE,
    );
    response.on_hover_text(hint);
}

/// Shared mode-tab styling and host automation gestures.
pub fn draw_mode_tabs<T: Enum + Copy + PartialEq + 'static>(
    ui: &mut egui::Ui,
    setter: &ParamSetter,
    param: &EnumParam<T>,
    modes: impl IntoIterator<Item = T>,
    label: impl Fn(T) -> &'static str,
    accent: Color32,
) {
    ui.horizontal_wrapped(|ui| {
        for mode in modes {
            let selected = param.value() == mode;
            let ink = if selected {
                Color32::from_rgb(14, 16, 24)
            } else {
                Color32::from_rgb(221, 225, 236)
            };
            let fill = if selected { accent } else { Color32::from_rgb(27, 29, 41) };
            let stroke =
                Stroke::new(1.0, if selected { accent } else { accent.gamma_multiply(0.45) });
            let button =
                egui::Button::new(RichText::new(label(mode)).size(11.0).strong().color(ink))
                    .fill(fill)
                    .stroke(stroke)
                    .corner_radius(6.0)
                    .min_size(egui::vec2(65.0, 24.0));
            if ui.add(button).clicked() && !selected {
                setter.begin_set_parameter(param);
                setter.set_parameter(param, mode);
                setter.end_set_parameter(param);
            }
        }
    });
}
