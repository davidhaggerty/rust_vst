//! Procedural background art for the pedal editors.
//!
//! Each box paints scenery behind its controls: a desert dusk, a synthwave
//! grid, a cactus dawn, glitch static, deep space, or a neon rift. Everything
//! is drawn with egui shapes — no image files, no SVG runtime — so a box stays
//! a single binary and the art stays crisp at any editor size.
//!
//! The paintings are static. "Random" detail (stars, glitch bars, grain) comes
//! from a hash of the shape index and the art rect, so a given editor size
//! always draws the same picture and no animation clock forces repaints.

use crate::editor::egui;

/// Height of the header band every box paints above its controls.
const DEFAULT_HEADER: f32 = 76.0;

/// Which painting to draw behind the controls.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Scene {
    /// Amber sun sinking behind layered dunes, saguaro silhouettes.
    DesertDusk,
    /// Magenta sun over a perspective grid running to the horizon.
    SynthGrid,
    /// Warm dawn with big cactus silhouettes and a low sun.
    CactusDawn,
    /// Torn horizontal bands, scanlines, chroma-shifted bars.
    GlitchStatic,
    /// Star field, nebula wash, ringed planet.
    DeepSpace,
    /// Meteor streaks falling through a cold star field.
    Starfall,
    /// Layered flat-topped mesas with a dusty horizon.
    Canyon,
    /// Diagonal neon stripes with a lightning rift.
    NeonRift,
}

/// A configured painting: the scene, its lead color, and the header height to
/// keep clear.
pub struct Scenery {
    scene: Scene,
    accent: egui::Color32,
    header: f32,
}

impl Scenery {
    /// Amber sun sinking behind layered dunes, with saguaro silhouettes.
    pub fn desert_dusk(accent: egui::Color32) -> Self {
        Self::new(Scene::DesertDusk, accent)
    }

    /// Magenta sun over a perspective grid running to the horizon.
    pub fn synth_grid(accent: egui::Color32) -> Self {
        Self::new(Scene::SynthGrid, accent)
    }

    /// Warm dawn with big cactus silhouettes and a low sun.
    pub fn cactus_dawn(accent: egui::Color32) -> Self {
        Self::new(Scene::CactusDawn, accent)
    }

    /// Torn horizontal bands, scanlines, chroma-shifted bars.
    pub fn glitch_static(accent: egui::Color32) -> Self {
        Self::new(Scene::GlitchStatic, accent)
    }

    /// Star field, nebula wash, ringed planet.
    pub fn deep_space(accent: egui::Color32) -> Self {
        Self::new(Scene::DeepSpace, accent)
    }

    /// Meteor streaks falling through a cold star field.
    pub fn starfall(accent: egui::Color32) -> Self {
        Self::new(Scene::Starfall, accent)
    }

    /// Layered flat-topped mesas with a dusty horizon.
    pub fn canyon(accent: egui::Color32) -> Self {
        Self::new(Scene::Canyon, accent)
    }

    /// Diagonal neon stripes with a lightning rift.
    pub fn neon_rift(accent: egui::Color32) -> Self {
        Self::new(Scene::NeonRift, accent)
    }

    fn new(scene: Scene, accent: egui::Color32) -> Self {
        Self { scene, accent, header: DEFAULT_HEADER }
    }

    /// Height of the header band to leave unpainted. Defaults to 76 points.
    pub fn header(mut self, height: f32) -> Self {
        self.header = height;
        self
    }

    /// Paint the scene into `rect`, the editor's full rect. The header band and
    /// a rounded border are left untouched so the crate's own band and title
    /// stay legible.
    pub fn paint(&self, ui: &egui::Ui, rect: egui::Rect) {
        // Full bleed below the header band: the art has to reach the editor
        // edges or it reads as a framed picture sitting inside the window.
        let art =
            egui::Rect::from_min_max(egui::pos2(rect.min.x, rect.min.y + self.header), rect.max);
        if art.width() < 80.0 || art.height() < 40.0 {
            return;
        }
        let painter = ui.painter().with_clip_rect(art);
        match self.scene {
            Scene::DesertDusk => desert_dusk(&painter, art, self.accent),
            Scene::SynthGrid => synth_grid(&painter, art, self.accent),
            Scene::CactusDawn => cactus_dawn(&painter, art, self.accent),
            Scene::GlitchStatic => glitch_static(&painter, art, self.accent),
            Scene::DeepSpace => deep_space(&painter, art, self.accent),
            Scene::Starfall => starfall(&painter, art, self.accent),
            Scene::Canyon => canyon(&painter, art, self.accent),
            Scene::NeonRift => neon_rift(&painter, art, self.accent),
        }
    }
}

// ---------------------------------------------------------------------------
// Scenes
// ---------------------------------------------------------------------------

/// Two-tone sky, a slitted sun, layered dunes, saguaro silhouettes.
fn desert_dusk(painter: &egui::Painter, art: egui::Rect, accent: egui::Color32) {
    let sky = (rgb(9, 6, 14), rgb(74, 26, 38));
    gradient(painter, art, sky.0, sky.1);
    sun(painter, art, 0.56, 0.66, rgb(249, 196, 111), 4, sky);
    dune(painter, art, 0.74, 30.0, 0.9, rgb(48, 24, 40));
    dune(painter, art, 0.86, 20.0, 2.3, rgb(26, 14, 24));
    cactus(painter, art, 0.14, 0.86, 52.0, rgb(12, 7, 12));
    cactus(painter, art, 0.26, 0.94, 34.0, rgb(12, 7, 12));
    cactus(painter, art, 0.84, 0.88, 60.0, rgb(12, 7, 12));
    horizon_haze(painter, art, accent.gamma_multiply(0.30));
}

/// Magenta sun cut by the horizon, cyan grid running to the vanishing point.
fn synth_grid(painter: &egui::Painter, art: egui::Rect, accent: egui::Color32) {
    let sky = (rgb(7, 6, 18), rgb(46, 12, 68));
    gradient(painter, art, sky.0, sky.1);
    let horizon = art.top() + art.height() * 0.55;
    sun(painter, art, 0.62, 0.42, rgb(255, 62, 154), 6, sky);
    painter.rect_filled(
        egui::Rect::from_min_max(egui::pos2(art.left(), horizon), art.max),
        0.0,
        rgb(14, 8, 32),
    );
    let grid = accent.gamma_multiply(0.85);
    painter.line_segment(
        [egui::pos2(art.left(), horizon), egui::pos2(art.right(), horizon)],
        egui::Stroke::new(1.6_f32, accent),
    );
    let vanish = egui::pos2(art.center().x, horizon);
    for step in -12..=12 {
        let x = art.center().x + step as f32 * art.width() / 12.0;
        painter
            .line_segment([vanish, egui::pos2(x, art.bottom())], egui::Stroke::new(1.0_f32, grid));
    }
    let depth = art.bottom() - horizon;
    for step in 1..=8 {
        let t = (step as f32 / 8.0).powf(2.1);
        let y = horizon + depth * t;
        painter.line_segment(
            [egui::pos2(art.left(), y), egui::pos2(art.right(), y)],
            egui::Stroke::new(1.0_f32, grid),
        );
    }
}

/// Dawn wash with big foreground cactus silhouettes.
fn cactus_dawn(painter: &egui::Painter, art: egui::Rect, accent: egui::Color32) {
    let sky = (rgb(12, 7, 20), rgb(168, 74, 46));
    gradient(painter, art, sky.0, sky.1);
    sun(painter, art, 0.30, 0.62, rgb(255, 214, 140), 3, sky);
    dune(painter, art, 0.80, 34.0, 1.4, rgb(74, 32, 44));
    cactus(painter, art, 0.70, 0.80, 110.0, rgb(14, 8, 18));
    cactus(painter, art, 0.86, 0.92, 70.0, rgb(18, 10, 22));
    cactus(painter, art, 0.10, 0.90, 58.0, rgb(18, 10, 22));
    horizon_haze(painter, art, accent.gamma_multiply(0.22));
}

/// Torn bands, scanlines, and chroma-shifted slices.
fn glitch_static(painter: &egui::Painter, art: egui::Rect, accent: egui::Color32) {
    painter.rect_filled(art, 0.0, rgb(12, 8, 14));
    let chroma = [accent, rgb(255, 60, 160), rgb(60, 235, 255)];
    for index in 0..64_u32 {
        let y = art.top() + hash01(index * 3 + 1) * art.height();
        let height = 1.5 + hash01(index * 3 + 2) * 7.0;
        let span_wide = hash01(index * 3 + 4) > 0.62;
        let left = if span_wide {
            art.left()
        } else {
            art.left() + (hash01(index * 3 + 3) - 0.5) * art.width() * 0.5
        };
        let width = if span_wide {
            art.width()
        } else {
            art.width() * (0.10 + hash01(index * 7 + 5) * 0.55)
        };
        let color = chroma[(index % 3) as usize].gamma_multiply(0.22 + hash01(index) * 0.30);
        painter.rect_filled(
            egui::Rect::from_min_size(egui::pos2(left, y), egui::vec2(width, height)),
            0.0,
            color,
        );
    }
    let scan = accent.gamma_multiply(0.06);
    let mut y = art.top();
    while y < art.bottom() {
        painter.line_segment(
            [egui::pos2(art.left(), y), egui::pos2(art.right(), y)],
            egui::Stroke::new(1.0_f32, scan),
        );
        y += 4.0;
    }
}

/// Star field, nebula wash, ringed planet.
fn deep_space(painter: &egui::Painter, art: egui::Rect, accent: egui::Color32) {
    gradient(painter, art, rgb(4, 4, 10), rgb(22, 28, 56));
    for blob in 0..3_u32 {
        let center = egui::pos2(
            art.left() + hash01(blob * 11 + 1) * art.width(),
            art.top() + hash01(blob * 11 + 2) * art.height(),
        );
        let radius = art.height() * (0.28 + hash01(blob * 11 + 3) * 0.24);
        painter.circle_filled(center, radius, accent.gamma_multiply(0.05));
        painter.circle_filled(center, radius * 0.62, rgb(120, 90, 255).gamma_multiply(0.05));
    }
    for index in 0..150_u32 {
        let x = art.left() + hash01(index * 5 + 1) * art.width();
        let y = art.top() + hash01(index * 5 + 2) * art.height();
        let radius = 0.5 + hash01(index * 5 + 3).powf(3.0) * 1.7;
        let tint = hash01(index * 5 + 4);
        let color = if tint > 0.86 { accent } else { rgb(238, 240, 255) };
        painter.circle_filled(egui::pos2(x, y), radius, color.gamma_multiply(0.35 + tint * 0.55));
    }
    let planet = egui::pos2(art.right() - art.width() * 0.18, art.top() + art.height() * 0.86);
    let radius = art.height() * 0.17;
    let band = accent.gamma_multiply(0.55);
    // Far half of the ring, then the planet, then the near half over the disc,
    // so the planet sits inside its ring instead of behind a wire.
    arc(painter, planet, radius * 1.9, std::f32::consts::PI, std::f32::consts::TAU, band);
    painter.circle_filled(planet, radius, rgb(58, 44, 96));
    painter.circle_stroke(planet, radius, egui::Stroke::new(1.2_f32, accent.gamma_multiply(0.5)));
    arc(painter, planet, radius * 1.9, 0.0, std::f32::consts::PI, band);
}

/// Meteor streaks falling through a cold star field.
fn starfall(painter: &egui::Painter, art: egui::Rect, accent: egui::Color32) {
    gradient(painter, art, rgb(4, 5, 14), rgb(18, 16, 44));
    for index in 0..110_u32 {
        let x = art.left() + hash01(index * 7 + 1) * art.width();
        let y = art.top() + hash01(index * 7 + 2) * art.height();
        let bright = 0.20 + hash01(index * 7 + 3) * 0.55;
        painter.circle_filled(egui::pos2(x, y), 0.7, rgb(232, 236, 255).gamma_multiply(bright));
    }
    for index in 0..14_u32 {
        let x = art.left() + hash01(index * 13 + 5) * art.width();
        let y = art.top() + hash01(index * 13 + 6) * art.height() * 0.8;
        let length = 26.0 + hash01(index * 13 + 7) * 70.0;
        let angle = 0.9 + hash01(index * 13 + 8) * 0.35;
        let tail = egui::pos2(x + length * angle.cos(), y + length * angle.sin());
        let head = egui::pos2(x, y);
        painter.line_segment([head, tail], egui::Stroke::new(2.6_f32, accent.gamma_multiply(0.12)));
        painter.line_segment([head, tail], egui::Stroke::new(0.9_f32, accent.gamma_multiply(0.55)));
        painter.circle_filled(head, 1.6, accent.gamma_multiply(0.85));
    }
    horizon_haze(painter, art, accent.gamma_multiply(0.18));
}

/// Layered flat-topped mesas under a dusty sky.
fn canyon(painter: &egui::Painter, art: egui::Rect, accent: egui::Color32) {
    let sky = (rgb(24, 12, 30), rgb(104, 46, 54));
    gradient(painter, art, sky.0, sky.1);
    sun(painter, art, 0.74, 0.62, rgb(255, 176, 120), 3, sky);
    let layers = [(0.78, rgb(66, 32, 50), 0.55), (0.90, rgb(44, 20, 38), 0.75)];
    for (level, (base, color, width)) in layers.iter().enumerate() {
        let floor = art.top() + art.height() * base;
        let count = 4 + level * 2;
        for mesa in 0..count as u32 {
            let tx = hash01(mesa * 17 + level as u32 * 31 + 3);
            let left = art.left() + tx * art.width() - 20.0;
            let span = art.width() * *width * (0.10 + hash01(mesa * 17 + 9) * 0.18);
            let rise = art.height() * (0.08 + hash01(mesa * 17 + 11) * 0.20);
            painter.rect_filled(
                egui::Rect::from_min_max(
                    egui::pos2(left, floor - rise),
                    egui::pos2(left + span, art.bottom()),
                ),
                6.0,
                *color,
            );
        }
        painter.rect_filled(
            egui::Rect::from_min_max(egui::pos2(art.left(), floor), art.max),
            0.0,
            *color,
        );
    }
    let dust = egui::Rect::from_min_max(
        egui::pos2(art.left(), art.top() + art.height() * 0.52),
        egui::pos2(art.right(), art.top() + art.height() * 0.62),
    );
    painter.rect_filled(dust, 0.0, accent.gamma_multiply(0.07));
}

/// Diagonal neon stripes with a lightning rift and glow.
fn neon_rift(painter: &egui::Painter, art: egui::Rect, accent: egui::Color32) {
    gradient(painter, art, rgb(8, 5, 18), rgb(28, 10, 40));
    let stripe = accent.gamma_multiply(0.055);
    let step = 46.0;
    let mut offset = -art.height();
    while offset < art.width() {
        painter.line_segment(
            [
                egui::pos2(art.left() + offset, art.bottom()),
                egui::pos2(art.left() + offset + art.height(), art.top()),
            ],
            egui::Stroke::new(6.0_f32, stripe),
        );
        offset += step;
    }
    let bolt = vec![
        egui::pos2(art.left() + art.width() * 0.20, art.top()),
        egui::pos2(art.left() + art.width() * 0.42, art.top() + art.height() * 0.34),
        egui::pos2(art.left() + art.width() * 0.28, art.top() + art.height() * 0.42),
        egui::pos2(art.left() + art.width() * 0.50, art.top() + art.height() * 0.72),
        egui::pos2(art.left() + art.width() * 0.40, art.top() + art.height() * 0.74),
        egui::pos2(art.left() + art.width() * 0.58, art.bottom()),
    ];
    painter.add(egui::Shape::line(
        bolt.clone(),
        egui::Stroke::new(11.0_f32, accent.gamma_multiply(0.09)),
    ));
    painter.add(egui::Shape::line(
        bolt.clone(),
        egui::Stroke::new(4.0_f32, accent.gamma_multiply(0.18)),
    ));
    painter.add(egui::Shape::line(bolt, egui::Stroke::new(1.6_f32, accent.gamma_multiply(0.85))));
}

// ---------------------------------------------------------------------------
// Shared primitives
// ---------------------------------------------------------------------------

/// Vertical two-tone gradient, drawn as horizontal strips.
fn gradient(painter: &egui::Painter, art: egui::Rect, top: egui::Color32, bottom: egui::Color32) {
    const BANDS: usize = 42;
    let band_height = art.height() / BANDS as f32;
    for band in 0..BANDS {
        let t = band as f32 / (BANDS - 1) as f32;
        let y = art.top() + band as f32 * band_height;
        let strip = egui::Rect::from_min_max(
            egui::pos2(art.left(), y),
            egui::pos2(art.right(), y + band_height + 0.5),
        );
        painter.rect_filled(strip, 0.0, lerp_color(top, bottom, t));
    }
}

/// A sun disc at (`cx`, `cy`) in fraction-of-art coordinates, cut by `slits`
/// horizontal gaps below its midline. The gaps take the sky color at their own
/// height, so they read as the sun setting through haze rather than as bars
/// painted over it.
fn sun(
    painter: &egui::Painter,
    art: egui::Rect,
    cx: f32,
    cy: f32,
    color: egui::Color32,
    slits: usize,
    sky: (egui::Color32, egui::Color32),
) {
    let center = egui::pos2(art.left() + art.width() * cx, art.top() + art.height() * cy);
    let radius = art.height() * 0.145;
    painter.circle_filled(center, radius * 1.5, color.gamma_multiply(0.07));
    painter.circle_filled(center, radius, color.gamma_multiply(0.88));
    for slit in 0..slits {
        let t = (slit + 1) as f32 / (slits + 2) as f32;
        let y = center.y + radius * (t - 0.25);
        let height = 1.5 + t * 5.0;
        let half = (radius * radius - (y - center.y).powi(2)).max(0.0).sqrt();
        let sky_here = lerp_color(sky.0, sky.1, ((y - art.top()) / art.height()).clamp(0.0, 1.0));
        painter.rect_filled(
            egui::Rect::from_min_size(
                egui::pos2(center.x - half, y),
                egui::vec2(half * 2.0, height),
            ),
            0.0,
            sky_here,
        );
    }
}

/// One dune: a wavy crest swept across the art, filled to the bottom edge.
/// `base` is the fraction of the art height where the crest averages.
fn dune(
    painter: &egui::Painter,
    art: egui::Rect,
    base: f32,
    amplitude: f32,
    phase: f32,
    color: egui::Color32,
) {
    let crest = art.top() + art.height() * base;
    let step = 3.0;
    let mut x = art.left();
    while x < art.right() {
        let along = (x - art.left()) / art.width() * std::f32::consts::TAU * 1.4 + phase;
        let top = crest + along.sin() * amplitude;
        painter.rect_filled(
            egui::Rect::from_min_max(egui::pos2(x, top), egui::pos2(x + step, art.bottom())),
            0.0,
            color,
        );
        x += step;
    }
}

/// A saguaro silhouette: trunk plus two arms, `height` is the trunk height.
fn cactus(
    painter: &egui::Painter,
    art: egui::Rect,
    cx: f32,
    base: f32,
    height: f32,
    color: egui::Color32,
) {
    let trunk_width = (height * 0.22).clamp(5.0, 26.0);
    let foot = art.top() + art.height() * base;
    let center = egui::pos2(art.left() + art.width() * cx, foot);
    let trunk = egui::Rect::from_min_max(
        egui::pos2(center.x - trunk_width / 2.0, foot - height),
        egui::pos2(center.x + trunk_width / 2.0, foot + 30.0),
    );
    painter.rect_filled(trunk, trunk_width / 2.0, color);
    for side in [-1.0_f32, 1.0] {
        let arm_x = center.x + side * trunk_width * 1.25;
        let elbow = foot - height * 0.42;
        let arm_top = foot - height * 0.78;
        let thickness = trunk_width * 0.8;
        painter.rect_filled(
            egui::Rect::from_min_max(
                egui::pos2(center.x.min(arm_x), elbow),
                egui::pos2(center.x.max(arm_x), elbow + thickness),
            ),
            thickness / 2.0,
            color,
        );
        painter.rect_filled(
            egui::Rect::from_min_max(
                egui::pos2(arm_x - thickness / 2.0, arm_top),
                egui::pos2(arm_x + thickness / 2.0, elbow + thickness),
            ),
            thickness / 2.0,
            color,
        );
    }
}

/// An elliptical arc, used for the near and far halves of a planet ring.
fn arc(
    painter: &egui::Painter,
    center: egui::Pos2,
    radius_x: f32,
    from: f32,
    to: f32,
    color: egui::Color32,
) {
    const STEPS: usize = 28;
    let mut points = Vec::with_capacity(STEPS + 1);
    for step in 0..=STEPS {
        let angle = from + (to - from) * step as f32 / STEPS as f32;
        points.push(egui::pos2(
            center.x + angle.cos() * radius_x,
            center.y + angle.sin() * radius_x * 0.55,
        ));
    }
    painter.add(egui::Shape::line(points, egui::Stroke::new(1.3_f32, color)));
}

/// A soft band of light along the horizon, tying the art to the accent color.
fn horizon_haze(painter: &egui::Painter, art: egui::Rect, color: egui::Color32) {
    let center = egui::pos2(art.center().x, art.bottom() - art.height() * 0.18);
    painter.circle_filled(center, art.width() * 0.42, color.gamma_multiply(0.16));
}

fn lerp_color(a: egui::Color32, b: egui::Color32, t: f32) -> egui::Color32 {
    let t = t.clamp(0.0, 1.0);
    let mix = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t) as u8;
    egui::Color32::from_rgb(mix(a.r(), b.r()), mix(a.g(), b.g()), mix(a.b(), b.b()))
}

fn rgb(r: u8, g: u8, b: u8) -> egui::Color32 {
    egui::Color32::from_rgb(r, g, b)
}

/// Deterministic hash in `[0, 1)` so static detail is stable across frames.
fn hash01(seed: u32) -> f32 {
    let mut x = seed.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
    x ^= x >> 15;
    x = x.wrapping_mul(2_246_822_519);
    x ^= x >> 13;
    (x & 0x00FF_FFFF) as f32 / 16_777_216.0
}
