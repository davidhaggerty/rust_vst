//! Static response plot for the Tilt stage. No host state or audio telemetry.

use pedal_shared::editor::egui;
use pedal_shared::TUNING_RATE;

use crate::stages::tilt;

const FREQUENCIES: [f32; 4] = [50.0, 200.0, 1_000.0, 10_000.0];
const MIN_HZ: f32 = 40.0;
const MAX_HZ: f32 = 16_000.0;
const FLOOR_DB: f32 = -24.0;

fn x_fraction(hz: f32) -> f32 {
    (hz / MIN_HZ).ln() / (MAX_HZ / MIN_HZ).ln()
}

pub(crate) fn draw(ui: &mut egui::Ui, tilt: f32, mix: f32, accent: egui::Color32) {
    ui.label("Tilt response · 48 kHz reference · before Level");
    let width = ui.available_width().clamp(100.0, 390.0);
    let (outer, _) = ui.allocate_exact_size(egui::vec2(width, 90.0), egui::Sense::hover());
    let plot = egui::Rect::from_min_max(
        outer.min + egui::vec2(31.0, 7.0),
        outer.max - egui::vec2(9.0, 19.0),
    );
    let painter = ui.painter();
    painter.rect_filled(plot, 4.0, egui::Color32::from_gray(16));
    let x = |hz| egui::lerp(plot.x_range(), x_fraction(hz));
    let y = |db: f32| egui::lerp(plot.y_range(), (db / FLOOR_DB).clamp(0.0, 1.0));
    let font = egui::FontId::monospace(10.0);
    let ink = egui::Color32::from_gray(185);
    let grid = egui::Stroke::new(1.0, egui::Color32::from_gray(55));
    for (hz, label) in FREQUENCIES.into_iter().zip(["50", "200", "1k", "10k"]) {
        let x = x(hz);
        painter.vline(x, plot.y_range(), grid);
        painter.text(
            egui::pos2(x, plot.bottom() + 4.0),
            egui::Align2::CENTER_TOP,
            label,
            font.clone(),
            ink,
        );
    }
    for (db, label) in [(0.0, "0 dB"), (-12.0, "−12"), (FLOOR_DB, "−24")] {
        let y = y(db);
        painter.hline(plot.x_range(), y, grid);
        painter.text(
            egui::pos2(plot.left() - 4.0, y),
            egui::Align2::RIGHT_CENTER,
            label,
            font.clone(),
            ink,
        );
    }
    let points: Vec<_> = (0..=64)
        .map(|i| {
            let hz = MIN_HZ * (MAX_HZ / MIN_HZ).powf(i as f32 / 64.0);
            egui::pos2(x(hz), y(tilt::response_db(hz, tilt, mix, TUNING_RATE)))
        })
        .collect();
    painter.add(egui::Shape::line(points, egui::Stroke::new(1.8, accent)));
}
