//! Shared egui widgets, theme palettes, and arc knobs.
//!
//! Drag to adjust, Shift+drag for fine control, scroll to nudge, or
//! double-click to reset. A single click focuses the knob without changing
//! its value. Hover for the label and current value.

use crate::editor::egui;
use nice_plug::prelude::{BoolParam, FloatParam, Param, ParamSetter};

mod header;
pub use header::{draw_header_controls, draw_mode_tabs, Preview};
pub use widgets::*;
// Background art lives beside the palettes so call sites stay `pui::Scenery`.
pub use crate::scenery::{Scene, Scenery};

// ---------------------------------------------------------------------------
// Theme
// ---------------------------------------------------------------------------

/// A visual palette plus a couple of layout knobs. Built once per plugin and
/// applied to the egui context in the editor closure.
#[derive(Clone)]
pub struct Palette {
    /// Overall text color.
    pub override_text: egui::Color32,
    /// Background fills for the four widget states.
    pub widget_bg: WidgetBg,
    /// Stroke colors for inactive/active widget borders.
    pub inactive_stroke: egui::Color32,
    pub active_stroke: egui::Color32,
    /// Horizontal/vertical spacing between widgets.
    pub item_spacing: egui::Vec2,
    /// Default slider width in logical points.
    pub slider_width: f32,
}

/// Background fills for the four egui widget interaction states.
#[derive(Clone)]
pub struct WidgetBg {
    pub noninteractive: egui::Color32,
    pub inactive: egui::Color32,
    pub hovered: egui::Color32,
    pub active: egui::Color32,
}

impl Palette {
    /// Apply this palette to an egui context as the active style.
    pub fn apply(&self, ctx: &egui::Context) {
        let mut style = (*ctx.style_of(egui::Theme::Dark)).clone();
        style.visuals = egui::Visuals::dark();
        style.visuals.override_text_color = Some(self.override_text);
        style.visuals.widgets.noninteractive.bg_fill = self.widget_bg.noninteractive;
        style.visuals.widgets.inactive.bg_fill = self.widget_bg.inactive;
        style.visuals.widgets.hovered.bg_fill = self.widget_bg.hovered;
        style.visuals.widgets.active.bg_fill = self.widget_bg.active;
        style.visuals.widgets.inactive.bg_stroke.color = self.inactive_stroke;
        style.visuals.widgets.active.bg_stroke.color = self.active_stroke;
        style.spacing.slider_width = self.slider_width;
        style.spacing.item_spacing = self.item_spacing;
        // egui 0.37 keeps a separate style per theme; write both so the palette
        // wins whichever theme the host environment reports.
        ctx.set_style_of(egui::Theme::Dark, style.clone());
        ctx.set_style_of(egui::Theme::Light, style);
    }

    // Per-pedal palettes -----------------------------------------------------

    /// Neon-on-deep-purple palette.
    pub fn synthwave() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(238, 232, 255),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(24, 14, 52),
                inactive: egui::Color32::from_rgb(40, 22, 77),
                hovered: egui::Color32::from_rgb(60, 32, 108),
                active: egui::Color32::from_rgb(83, 44, 140),
            },
            inactive_stroke: egui::Color32::from_rgb(78, 245, 255),
            active_stroke: egui::Color32::from_rgb(255, 95, 214),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Cool blue/teal palette.
    pub fn arcade() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(224, 235, 247),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(12, 18, 28),
                inactive: egui::Color32::from_rgb(23, 35, 54),
                hovered: egui::Color32::from_rgb(31, 50, 77),
                active: egui::Color32::from_rgb(44, 71, 108),
            },
            inactive_stroke: egui::Color32::from_rgb(83, 121, 158),
            active_stroke: egui::Color32::from_rgb(165, 228, 255),
            item_spacing: egui::vec2(6.0, 6.0),
            slider_width: 145.0,
        }
    }

    /// Warm amber palette.
    pub fn forge() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(230, 218, 190),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(21, 22, 28),
                inactive: egui::Color32::from_rgb(40, 34, 29),
                hovered: egui::Color32::from_rgb(59, 47, 36),
                active: egui::Color32::from_rgb(81, 60, 39),
            },
            inactive_stroke: egui::Color32::from_rgb(134, 103, 68),
            active_stroke: egui::Color32::from_rgb(242, 185, 119),
            item_spacing: egui::vec2(7.0, 7.0),
            slider_width: 145.0,
        }
    }

    /// Hot orange/red palette.
    pub fn glitch() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(246, 223, 211),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(20, 13, 19),
                inactive: egui::Color32::from_rgb(38, 24, 31),
                hovered: egui::Color32::from_rgb(54, 33, 40),
                active: egui::Color32::from_rgb(68, 40, 44),
            },
            inactive_stroke: egui::Color32::from_rgb(132, 85, 76),
            active_stroke: egui::Color32::from_rgb(255, 145, 108),
            item_spacing: egui::vec2(8.0, 7.0),
            slider_width: 145.0,
        }
    }

    /// Deep teal + neon-jade palette.
    pub fn jade() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(214, 240, 225),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(10, 26, 22),
                inactive: egui::Color32::from_rgb(18, 42, 34),
                hovered: egui::Color32::from_rgb(26, 58, 46),
                active: egui::Color32::from_rgb(38, 82, 62),
            },
            inactive_stroke: egui::Color32::from_rgb(80, 200, 140),
            active_stroke: egui::Color32::from_rgb(124, 255, 180),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Deep-space indigo + magenta palette.
    pub fn nebula() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(228, 220, 255),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(16, 12, 40),
                inactive: egui::Color32::from_rgb(28, 20, 66),
                hovered: egui::Color32::from_rgb(42, 30, 96),
                active: egui::Color32::from_rgb(58, 42, 128),
            },
            inactive_stroke: egui::Color32::from_rgb(120, 110, 230),
            active_stroke: egui::Color32::from_rgb(255, 120, 230),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Steel-blue jet palette.
    pub fn afterburner() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(222, 232, 245),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(16, 22, 34),
                inactive: egui::Color32::from_rgb(26, 36, 54),
                hovered: egui::Color32::from_rgb(38, 52, 78),
                active: egui::Color32::from_rgb(52, 70, 104),
            },
            inactive_stroke: egui::Color32::from_rgb(110, 150, 210),
            active_stroke: egui::Color32::from_rgb(120, 220, 255),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Deep violet-navy + warm gold palette.
    pub fn cathedral() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(238, 231, 220),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(18, 14, 34),
                inactive: egui::Color32::from_rgb(30, 22, 54),
                hovered: egui::Color32::from_rgb(44, 32, 76),
                active: egui::Color32::from_rgb(58, 42, 96),
            },
            inactive_stroke: egui::Color32::from_rgb(128, 108, 180),
            active_stroke: egui::Color32::from_rgb(255, 200, 120),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Disco hot-pink + lime palette.
    pub fn disco() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(240, 226, 255),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(28, 10, 34),
                inactive: egui::Color32::from_rgb(44, 16, 52),
                hovered: egui::Color32::from_rgb(62, 24, 74),
                active: egui::Color32::from_rgb(84, 34, 100),
            },
            inactive_stroke: egui::Color32::from_rgb(170, 90, 190),
            active_stroke: egui::Color32::from_rgb(255, 90, 200),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Cool studio blue palette.
    pub fn studio() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(226, 234, 244),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(18, 22, 30),
                inactive: egui::Color32::from_rgb(28, 36, 50),
                hovered: egui::Color32::from_rgb(40, 52, 72),
                active: egui::Color32::from_rgb(54, 70, 96),
            },
            inactive_stroke: egui::Color32::from_rgb(100, 122, 150),
            active_stroke: egui::Color32::from_rgb(90, 170, 255),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Warm 70s walnut + amber palette.
    pub fn vintage() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(240, 224, 196),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(30, 20, 12),
                inactive: egui::Color32::from_rgb(48, 32, 18),
                hovered: egui::Color32::from_rgb(66, 44, 24),
                active: egui::Color32::from_rgb(88, 58, 30),
            },
            inactive_stroke: egui::Color32::from_rgb(150, 110, 70),
            active_stroke: egui::Color32::from_rgb(255, 200, 120),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Stage-crimson + amber spotlight palette.
    pub fn spotlight() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(250, 226, 210),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(30, 10, 12),
                inactive: egui::Color32::from_rgb(48, 16, 18),
                hovered: egui::Color32::from_rgb(68, 22, 26),
                active: egui::Color32::from_rgb(92, 30, 34),
            },
            inactive_stroke: egui::Color32::from_rgb(150, 70, 60),
            active_stroke: egui::Color32::from_rgb(255, 170, 90),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// 8-bit black + neon-green palette.
    pub fn pixel() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(215, 255, 240),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(12, 12, 18),
                inactive: egui::Color32::from_rgb(24, 24, 36),
                hovered: egui::Color32::from_rgb(40, 40, 60),
                active: egui::Color32::from_rgb(58, 58, 88),
            },
            inactive_stroke: egui::Color32::from_rgb(90, 90, 130),
            active_stroke: egui::Color32::from_rgb(60, 255, 190),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Obsidian + ghost-cyan palette.
    pub fn spectral() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(210, 235, 255),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(14, 16, 26),
                inactive: egui::Color32::from_rgb(26, 30, 48),
                hovered: egui::Color32::from_rgb(40, 46, 72),
                active: egui::Color32::from_rgb(56, 64, 98),
            },
            inactive_stroke: egui::Color32::from_rgb(90, 110, 150),
            active_stroke: egui::Color32::from_rgb(140, 230, 255),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Deep emerald + warm gold palette.
    pub fn harmony() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(226, 240, 230),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(10, 24, 20),
                inactive: egui::Color32::from_rgb(18, 40, 32),
                hovered: egui::Color32::from_rgb(28, 56, 45),
                active: egui::Color32::from_rgb(38, 74, 58),
            },
            inactive_stroke: egui::Color32::from_rgb(110, 160, 130),
            active_stroke: egui::Color32::from_rgb(255, 205, 120),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Deep ocean navy + coral palette.
    pub fn tide() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(218, 234, 246),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(11, 19, 30),
                inactive: egui::Color32::from_rgb(19, 33, 50),
                hovered: egui::Color32::from_rgb(29, 48, 70),
                active: egui::Color32::from_rgb(40, 64, 92),
            },
            inactive_stroke: egui::Color32::from_rgb(90, 130, 165),
            active_stroke: egui::Color32::from_rgb(140, 220, 255),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Obsidian + spectrum-violet palette.
    pub fn prism() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(228, 228, 246),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(14, 14, 24),
                inactive: egui::Color32::from_rgb(26, 26, 44),
                hovered: egui::Color32::from_rgb(40, 40, 66),
                active: egui::Color32::from_rgb(56, 56, 92),
            },
            inactive_stroke: egui::Color32::from_rgb(100, 100, 160),
            active_stroke: egui::Color32::from_rgb(150, 190, 255),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Charcoal + ice-blue palette.
    pub fn frost() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(228, 236, 246),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(18, 20, 28),
                inactive: egui::Color32::from_rgb(30, 34, 46),
                hovered: egui::Color32::from_rgb(44, 50, 66),
                active: egui::Color32::from_rgb(60, 68, 88),
            },
            inactive_stroke: egui::Color32::from_rgb(100, 125, 150),
            active_stroke: egui::Color32::from_rgb(170, 230, 255),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Slate + dual cyan/magenta palette.
    pub fn duo() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(226, 228, 242),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(16, 18, 28),
                inactive: egui::Color32::from_rgb(28, 32, 48),
                hovered: egui::Color32::from_rgb(42, 48, 70),
                active: egui::Color32::from_rgb(58, 66, 94),
            },
            inactive_stroke: egui::Color32::from_rgb(105, 118, 155),
            active_stroke: egui::Color32::from_rgb(140, 200, 255),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Teal + amber pong palette.
    pub fn paddle() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(218, 234, 238),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(14, 20, 26),
                inactive: egui::Color32::from_rgb(26, 38, 48),
                hovered: egui::Color32::from_rgb(40, 56, 70),
                active: egui::Color32::from_rgb(56, 78, 96),
            },
            inactive_stroke: egui::Color32::from_rgb(80, 120, 135),
            active_stroke: egui::Color32::from_rgb(120, 230, 200),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Warm amber/beer palette.
    pub fn beer() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(238, 226, 204),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(22, 17, 12),
                inactive: egui::Color32::from_rgb(38, 29, 18),
                hovered: egui::Color32::from_rgb(54, 41, 24),
                active: egui::Color32::from_rgb(72, 54, 30),
            },
            inactive_stroke: egui::Color32::from_rgb(150, 115, 70),
            active_stroke: egui::Color32::from_rgb(255, 205, 120),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Deep lagoon teal + ice-cyan palette.
    pub fn lagoon() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(215, 235, 242),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(9, 24, 32),
                inactive: egui::Color32::from_rgb(16, 40, 52),
                hovered: egui::Color32::from_rgb(24, 56, 72),
                active: egui::Color32::from_rgb(34, 76, 96),
            },
            inactive_stroke: egui::Color32::from_rgb(80, 145, 165),
            active_stroke: egui::Color32::from_rgb(110, 235, 255),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Warm amp-cream + brass palette.
    pub fn boing() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(238, 226, 204),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(26, 18, 12),
                inactive: egui::Color32::from_rgb(44, 30, 18),
                hovered: egui::Color32::from_rgb(60, 40, 24),
                active: egui::Color32::from_rgb(78, 52, 30),
            },
            inactive_stroke: egui::Color32::from_rgb(150, 115, 70),
            active_stroke: egui::Color32::from_rgb(220, 180, 120),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Deep indigo + hot-orange palette.
    pub fn spin() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(232, 224, 242),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(18, 16, 28),
                inactive: egui::Color32::from_rgb(32, 28, 50),
                hovered: egui::Color32::from_rgb(46, 40, 72),
                active: egui::Color32::from_rgb(62, 54, 96),
            },
            inactive_stroke: egui::Color32::from_rgb(130, 100, 160),
            active_stroke: egui::Color32::from_rgb(255, 160, 90),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Magnetic-tape crimson + violet palette.
    pub fn magnetic() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(230, 224, 242),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(18, 18, 26),
                inactive: egui::Color32::from_rgb(32, 30, 48),
                hovered: egui::Color32::from_rgb(46, 42, 68),
                active: egui::Color32::from_rgb(62, 56, 90),
            },
            inactive_stroke: egui::Color32::from_rgb(120, 100, 150),
            active_stroke: egui::Color32::from_rgb(255, 90, 120),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Plum + hot-pink palette.
    pub fn vowel() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(238, 226, 244),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(24, 13, 28),
                inactive: egui::Color32::from_rgb(42, 24, 50),
                hovered: egui::Color32::from_rgb(58, 32, 68),
                active: egui::Color32::from_rgb(76, 42, 90),
            },
            inactive_stroke: egui::Color32::from_rgb(150, 95, 165),
            active_stroke: egui::Color32::from_rgb(255, 140, 200),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Deep ocean + ice-cyan palette.
    pub fn rewind() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(218, 234, 242),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(14, 18, 24),
                inactive: egui::Color32::from_rgb(26, 34, 46),
                hovered: egui::Color32::from_rgb(38, 50, 66),
                active: egui::Color32::from_rgb(52, 68, 88),
            },
            inactive_stroke: egui::Color32::from_rgb(85, 125, 145),
            active_stroke: egui::Color32::from_rgb(120, 220, 255),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Gunmetal + amber sequencer palette.
    pub fn stepper() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(228, 232, 242),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(14, 16, 23),
                inactive: egui::Color32::from_rgb(26, 30, 44),
                hovered: egui::Color32::from_rgb(38, 44, 64),
                active: egui::Color32::from_rgb(52, 60, 88),
            },
            inactive_stroke: egui::Color32::from_rgb(95, 110, 140),
            active_stroke: egui::Color32::from_rgb(255, 210, 110),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Warm sunburst + amber palette.
    pub fn solar() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(240, 226, 200),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(30, 18, 9),
                inactive: egui::Color32::from_rgb(50, 30, 14),
                hovered: egui::Color32::from_rgb(68, 40, 18),
                active: egui::Color32::from_rgb(88, 52, 22),
            },
            inactive_stroke: egui::Color32::from_rgb(170, 120, 70),
            active_stroke: egui::Color32::from_rgb(255, 190, 90),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Walnut + brass tape-deck palette.
    pub fn reel() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(238, 226, 200),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(24, 19, 14),
                inactive: egui::Color32::from_rgb(42, 32, 22),
                hovered: egui::Color32::from_rgb(58, 44, 28),
                active: egui::Color32::from_rgb(76, 58, 36),
            },
            inactive_stroke: egui::Color32::from_rgb(155, 112, 68),
            active_stroke: egui::Color32::from_rgb(220, 170, 100),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Slate-teal + mint sway palette.
    pub fn sway() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(220, 238, 232),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(15, 19, 23),
                inactive: egui::Color32::from_rgb(27, 34, 40),
                hovered: egui::Color32::from_rgb(39, 49, 57),
                active: egui::Color32::from_rgb(52, 66, 76),
            },
            inactive_stroke: egui::Color32::from_rgb(88, 125, 118),
            active_stroke: egui::Color32::from_rgb(130, 230, 210),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Deep indigo + violet-sweep palette.
    pub fn drift() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(224, 228, 244),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(14, 16, 28),
                inactive: egui::Color32::from_rgb(26, 29, 50),
                hovered: egui::Color32::from_rgb(38, 42, 70),
                active: egui::Color32::from_rgb(52, 58, 94),
            },
            inactive_stroke: egui::Color32::from_rgb(100, 112, 155),
            active_stroke: egui::Color32::from_rgb(150, 190, 255),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Slate-violet + L/R duotone palette.
    pub fn side() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(226, 222, 242),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(17, 15, 24),
                inactive: egui::Color32::from_rgb(30, 27, 44),
                hovered: egui::Color32::from_rgb(44, 39, 64),
                active: egui::Color32::from_rgb(60, 53, 88),
            },
            inactive_stroke: egui::Color32::from_rgb(110, 102, 150),
            active_stroke: egui::Color32::from_rgb(170, 160, 255),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Charcoal + mint tuner palette.
    pub fn tune() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(224, 236, 228),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(17, 17, 22),
                inactive: egui::Color32::from_rgb(30, 31, 40),
                hovered: egui::Color32::from_rgb(44, 46, 58),
                active: egui::Color32::from_rgb(60, 63, 78),
            },
            inactive_stroke: egui::Color32::from_rgb(100, 130, 112),
            active_stroke: egui::Color32::from_rgb(140, 230, 190),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Deep plum + ember palette.
    pub fn treadle() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(232, 222, 240),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(20, 17, 24),
                inactive: egui::Color32::from_rgb(35, 29, 44),
                hovered: egui::Color32::from_rgb(50, 41, 62),
                active: egui::Color32::from_rgb(68, 55, 84),
            },
            inactive_stroke: egui::Color32::from_rgb(130, 100, 140),
            active_stroke: egui::Color32::from_rgb(255, 170, 120),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Worn-tape slate + brass palette.
    pub fn flutter() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(222, 228, 228),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(15, 19, 23),
                inactive: egui::Color32::from_rgb(27, 34, 40),
                hovered: egui::Color32::from_rgb(39, 48, 56),
                active: egui::Color32::from_rgb(53, 64, 74),
            },
            inactive_stroke: egui::Color32::from_rgb(100, 120, 120),
            active_stroke: egui::Color32::from_rgb(200, 180, 130),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Warm walnut + ember palette.
    pub fn seesaw() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(236, 226, 208),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(22, 18, 16),
                inactive: egui::Color32::from_rgb(38, 30, 24),
                hovered: egui::Color32::from_rgb(54, 42, 32),
                active: egui::Color32::from_rgb(72, 56, 42),
            },
            inactive_stroke: egui::Color32::from_rgb(150, 112, 72),
            active_stroke: egui::Color32::from_rgb(255, 190, 110),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Deep crimson-black palette.
    pub fn velcro() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(240, 222, 230),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(20, 16, 22),
                inactive: egui::Color32::from_rgb(36, 27, 40),
                hovered: egui::Color32::from_rgb(52, 38, 56),
                active: egui::Color32::from_rgb(70, 50, 76),
            },
            inactive_stroke: egui::Color32::from_rgb(140, 88, 108),
            active_stroke: egui::Color32::from_rgb(255, 120, 150),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Rich gold + walnut palette.
    pub fn gold() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(240, 228, 200),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(20, 17, 12),
                inactive: egui::Color32::from_rgb(36, 30, 20),
                hovered: egui::Color32::from_rgb(52, 42, 26),
                active: egui::Color32::from_rgb(70, 56, 34),
            },
            inactive_stroke: egui::Color32::from_rgb(150, 118, 68),
            active_stroke: egui::Color32::from_rgb(255, 205, 120),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Midnight + amber beat-grid palette.
    pub fn sync() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(224, 230, 242),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(13, 15, 22),
                inactive: egui::Color32::from_rgb(25, 29, 44),
                hovered: egui::Color32::from_rgb(37, 43, 64),
                active: egui::Color32::from_rgb(51, 59, 86),
            },
            inactive_stroke: egui::Color32::from_rgb(100, 114, 145),
            active_stroke: egui::Color32::from_rgb(255, 210, 110),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Worn brown + brass palette.
    pub fn dust() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(236, 224, 200),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(21, 18, 14),
                inactive: egui::Color32::from_rgb(37, 31, 22),
                hovered: egui::Color32::from_rgb(53, 43, 30),
                active: egui::Color32::from_rgb(71, 57, 38),
            },
            inactive_stroke: egui::Color32::from_rgb(145, 108, 66),
            active_stroke: egui::Color32::from_rgb(220, 180, 110),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Steel-blue clean palette.
    pub fn boost() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(222, 232, 242),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(17, 19, 24),
                inactive: egui::Color32::from_rgb(29, 33, 42),
                hovered: egui::Color32::from_rgb(42, 48, 60),
                active: egui::Color32::from_rgb(56, 64, 80),
            },
            inactive_stroke: egui::Color32::from_rgb(95, 120, 140),
            active_stroke: egui::Color32::from_rgb(140, 220, 255),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Deep violet + mint-octave palette.
    pub fn octave() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(232, 224, 242),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(17, 14, 24),
                inactive: egui::Color32::from_rgb(30, 24, 44),
                hovered: egui::Color32::from_rgb(44, 34, 64),
                active: egui::Color32::from_rgb(60, 46, 86),
            },
            inactive_stroke: egui::Color32::from_rgb(130, 92, 165),
            active_stroke: egui::Color32::from_rgb(190, 120, 255),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Dark iron + red-hot palette.
    pub fn iron() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(232, 220, 228),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(15, 14, 19),
                inactive: egui::Color32::from_rgb(28, 26, 36),
                hovered: egui::Color32::from_rgb(41, 37, 52),
                active: egui::Color32::from_rgb(56, 50, 70),
            },
            inactive_stroke: egui::Color32::from_rgb(125, 88, 100),
            active_stroke: egui::Color32::from_rgb(255, 100, 100),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Deep indigo + violet halo palette.
    pub fn halo() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(224, 220, 240),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(14, 16, 27),
                inactive: egui::Color32::from_rgb(26, 29, 49),
                hovered: egui::Color32::from_rgb(38, 42, 70),
                active: egui::Color32::from_rgb(52, 57, 94),
            },
            inactive_stroke: egui::Color32::from_rgb(108, 102, 150),
            active_stroke: egui::Color32::from_rgb(180, 170, 255),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Deep green-slate palette.
    pub fn gate() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(222, 236, 228),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(15, 17, 21),
                inactive: egui::Color32::from_rgb(27, 31, 38),
                hovered: egui::Color32::from_rgb(39, 45, 54),
                active: egui::Color32::from_rgb(53, 61, 72),
            },
            inactive_stroke: egui::Color32::from_rgb(92, 128, 115),
            active_stroke: egui::Color32::from_rgb(150, 220, 200),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Warm walnut + amber-tube palette.
    pub fn opto() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(236, 226, 210),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(18, 16, 20),
                inactive: egui::Color32::from_rgb(32, 28, 36),
                hovered: egui::Color32::from_rgb(46, 40, 52),
                active: egui::Color32::from_rgb(62, 54, 70),
            },
            inactive_stroke: egui::Color32::from_rgb(135, 102, 72),
            active_stroke: egui::Color32::from_rgb(255, 180, 110),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Slate-teal + mint mono-to-stereo palette.
    pub fn wide() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(220, 236, 228),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(15, 19, 23),
                inactive: egui::Color32::from_rgb(27, 34, 40),
                hovered: egui::Color32::from_rgb(39, 49, 57),
                active: egui::Color32::from_rgb(53, 66, 76),
            },
            inactive_stroke: egui::Color32::from_rgb(88, 125, 112),
            active_stroke: egui::Color32::from_rgb(120, 220, 200),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Navy + ice-air palette.
    pub fn sparkle() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(222, 230, 242),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(15, 17, 24),
                inactive: egui::Color32::from_rgb(27, 31, 44),
                hovered: egui::Color32::from_rgb(39, 45, 64),
                active: egui::Color32::from_rgb(53, 61, 86),
            },
            inactive_stroke: egui::Color32::from_rgb(98, 112, 142),
            active_stroke: egui::Color32::from_rgb(190, 220, 255),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Slate + dual cyan/magenta palette.
    pub fn dual() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(222, 228, 242),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(15, 17, 24),
                inactive: egui::Color32::from_rgb(27, 31, 44),
                hovered: egui::Color32::from_rgb(39, 45, 64),
                active: egui::Color32::from_rgb(53, 61, 86),
            },
            inactive_stroke: egui::Color32::from_rgb(98, 112, 142),
            active_stroke: egui::Color32::from_rgb(140, 200, 255),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Deep green + mint/violet duo palette.
    pub fn harmo() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(222, 236, 228),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(14, 20, 17),
                inactive: egui::Color32::from_rgb(26, 36, 30),
                hovered: egui::Color32::from_rgb(38, 52, 43),
                active: egui::Color32::from_rgb(52, 70, 58),
            },
            inactive_stroke: egui::Color32::from_rgb(92, 128, 108),
            active_stroke: egui::Color32::from_rgb(150, 230, 190),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Deep violet + lavender palette.
    pub fn bend() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(232, 224, 242),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(18, 15, 24),
                inactive: egui::Color32::from_rgb(32, 27, 44),
                hovered: egui::Color32::from_rgb(46, 39, 64),
                active: egui::Color32::from_rgb(62, 53, 86),
            },
            inactive_stroke: egui::Color32::from_rgb(132, 102, 165),
            active_stroke: egui::Color32::from_rgb(190, 150, 255),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Deep indigo + ice-blue vibe palette.
    pub fn vibe() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(222, 230, 242),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(13, 15, 24),
                inactive: egui::Color32::from_rgb(25, 29, 46),
                hovered: egui::Color32::from_rgb(37, 43, 66),
                active: egui::Color32::from_rgb(51, 59, 88),
            },
            inactive_stroke: egui::Color32::from_rgb(95, 110, 145),
            active_stroke: egui::Color32::from_rgb(140, 200, 255),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Deep navy + ice palette.
    pub fn sub() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(220, 232, 244),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(13, 15, 24),
                inactive: egui::Color32::from_rgb(25, 29, 46),
                hovered: egui::Color32::from_rgb(37, 43, 66),
                active: egui::Color32::from_rgb(51, 59, 88),
            },
            inactive_stroke: egui::Color32::from_rgb(92, 112, 145),
            active_stroke: egui::Color32::from_rgb(120, 200, 255),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Charcoal + ember wall palette.
    pub fn brick() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(232, 224, 212),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(17, 15, 18),
                inactive: egui::Color32::from_rgb(30, 26, 32),
                hovered: egui::Color32::from_rgb(44, 38, 46),
                active: egui::Color32::from_rgb(60, 52, 62),
            },
            inactive_stroke: egui::Color32::from_rgb(128, 98, 66),
            active_stroke: egui::Color32::from_rgb(255, 160, 90),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Slate-violet + L/R duotone palette.
    pub fn mono() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(222, 216, 238),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(16, 15, 22),
                inactive: egui::Color32::from_rgb(28, 26, 40),
                hovered: egui::Color32::from_rgb(41, 38, 58),
                active: egui::Color32::from_rgb(55, 51, 78),
            },
            inactive_stroke: egui::Color32::from_rgb(115, 105, 145),
            active_stroke: egui::Color32::from_rgb(190, 170, 220),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Charcoal + bug-pink palette.
    pub fn bug() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(236, 224, 230),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(17, 15, 19),
                inactive: egui::Color32::from_rgb(30, 26, 34),
                hovered: egui::Color32::from_rgb(44, 37, 49),
                active: egui::Color32::from_rgb(60, 50, 66),
            },
            inactive_stroke: egui::Color32::from_rgb(125, 92, 108),
            active_stroke: egui::Color32::from_rgb(255, 120, 140),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Slate + lavender-vinyl palette.
    pub fn vinyl() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(224, 216, 238),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(16, 15, 21),
                inactive: egui::Color32::from_rgb(28, 26, 38),
                hovered: egui::Color32::from_rgb(41, 38, 55),
                active: egui::Color32::from_rgb(55, 51, 74),
            },
            inactive_stroke: egui::Color32::from_rgb(118, 106, 148),
            active_stroke: egui::Color32::from_rgb(190, 170, 220),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Deep navy + sky palette.
    pub fn swell() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(218, 228, 242),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(13, 15, 24),
                inactive: egui::Color32::from_rgb(25, 29, 46),
                hovered: egui::Color32::from_rgb(37, 43, 66),
                active: egui::Color32::from_rgb(51, 59, 88),
            },
            inactive_stroke: egui::Color32::from_rgb(92, 112, 145),
            active_stroke: egui::Color32::from_rgb(140, 190, 255),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Deep indigo + mint/violet palette.
    pub fn fusion() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(222, 226, 242),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(14, 16, 26),
                inactive: egui::Color32::from_rgb(26, 30, 48),
                hovered: egui::Color32::from_rgb(38, 44, 68),
                active: egui::Color32::from_rgb(52, 60, 92),
            },
            inactive_stroke: egui::Color32::from_rgb(100, 104, 150),
            active_stroke: egui::Color32::from_rgb(170, 170, 255),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Charcoal + violet palette.
    pub fn hold() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(226, 220, 240),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(17, 15, 22),
                inactive: egui::Color32::from_rgb(30, 26, 40),
                hovered: egui::Color32::from_rgb(44, 38, 58),
                active: egui::Color32::from_rgb(60, 52, 78),
            },
            inactive_stroke: egui::Color32::from_rgb(122, 106, 148),
            active_stroke: egui::Color32::from_rgb(190, 170, 220),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Deep navy + ice palette.
    pub fn noise() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(218, 232, 242),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(15, 17, 23),
                inactive: egui::Color32::from_rgb(27, 31, 42),
                hovered: egui::Color32::from_rgb(39, 45, 60),
                active: egui::Color32::from_rgb(53, 61, 82),
            },
            inactive_stroke: egui::Color32::from_rgb(92, 118, 142),
            active_stroke: egui::Color32::from_rgb(150, 220, 255),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Deep navy + sky palette.
    pub fn cascade() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(218, 230, 242),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(13, 15, 24),
                inactive: egui::Color32::from_rgb(25, 29, 46),
                hovered: egui::Color32::from_rgb(37, 43, 66),
                active: egui::Color32::from_rgb(51, 59, 88),
            },
            inactive_stroke: egui::Color32::from_rgb(92, 114, 145),
            active_stroke: egui::Color32::from_rgb(140, 200, 255),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }

    /// Slate + sky palette.
    pub fn duck() -> Self {
        Self {
            override_text: egui::Color32::from_rgb(222, 230, 242),
            widget_bg: WidgetBg {
                noninteractive: egui::Color32::from_rgb(15, 16, 22),
                inactive: egui::Color32::from_rgb(27, 30, 42),
                hovered: egui::Color32::from_rgb(39, 44, 60),
                active: egui::Color32::from_rgb(53, 60, 82),
            },
            inactive_stroke: egui::Color32::from_rgb(100, 116, 142),
            active_stroke: egui::Color32::from_rgb(180, 200, 230),
            item_spacing: egui::vec2(4.0, 3.0),
            slider_width: 145.0,
        }
    }
}

// ---------------------------------------------------------------------------
// Widgets
// ---------------------------------------------------------------------------

mod widgets {
    use super::*;

    /// Knob arc geometry (radians). Shared by every knob so the feel is uniform.
    const MIN_ANGLE: f32 = -2.35;
    const MAX_ANGLE: f32 = 0.78;

    /// Sizing knobs can opt into. The default size is compact.
    #[derive(Clone, Copy)]
    pub struct KnobSize {
        /// Total widget footprint (width, height).
        pub widget: egui::Vec2,
        /// Knob diameter (the circle is centered in the top `dial_height`).
        pub dial_height: f32,
        /// Radius of the knob circle.
        pub radius: f32,
    }

    impl KnobSize {
        /// Compact knob.
        pub const fn compact() -> Self {
            Self { widget: egui::vec2(70.0, 86.0), dial_height: 56.0, radius: 20.0 }
        }

        /// Medium knob.
        pub const fn medium() -> Self {
            Self { widget: egui::vec2(86.0, 102.0), dial_height: 68.0, radius: 24.0 }
        }

        /// Large knob (ChoirGrain size).
        pub const fn large() -> Self {
            Self { widget: egui::vec2(92.0, 108.0), dial_height: 74.0, radius: 26.0 }
        }
    }

    impl Default for KnobSize {
        fn default() -> Self {
            Self::medium()
        }
    }

    /// Draw a labeled arc knob bound to a `FloatParam`.
    ///
    /// Interaction: drag to set, **Shift+drag** for fine control, **scroll**
    /// to nudge, **double-click** to reset. The value no longer jumps on a
    /// plain click.
    pub fn draw_knob(
        ui: &mut egui::Ui,
        label: &str,
        param: &FloatParam,
        setter: &ParamSetter,
        accent: egui::Color32,
        size: KnobSize,
    ) -> egui::Response {
        draw_knob_with_colors(ui, label, param, setter, accent, size, KnobColors::default())
    }

    /// Knob with a custom color scheme (used by pedals that want their own dial
    /// fill/track colors instead of the accent-driven default).
    pub fn draw_knob_with_colors(
        ui: &mut egui::Ui,
        label: &str,
        param: &FloatParam,
        setter: &ParamSetter,
        accent: egui::Color32,
        size: KnobSize,
        colors: KnobColors,
    ) -> egui::Response {
        let (rect, mut response) =
            ui.allocate_exact_size(size.widget, egui::Sense::click_and_drag());
        let knob_rect = egui::Rect::from_min_max(
            rect.min,
            egui::pos2(rect.max.x, rect.min.y + size.dial_height),
        );
        let center = knob_rect.center();
        let radius = size.radius;

        let modifiers = ui.input(|i| i.modifiers);
        let shift = modifiers.shift;

        // --- interaction ----------------------------------------------------

        if response.drag_started() {
            setter.begin_set_parameter(param);
        }

        if response.dragged() {
            if let Some(pos) = response.interact_pointer_pos() {
                if shift {
                    // Fine control: vertical drag moves the normalized value
                    // relative to its current position at 0.25x speed.
                    let normalized = param.modulated_normalized_value().clamp(0.0, 1.0);
                    let delta_pixels = center.y - pos.y; // up = positive
                    let delta = (delta_pixels / (size.dial_height.max(1.0) * 4.0)).clamp(-0.1, 0.1);
                    let target = (normalized + delta).clamp(0.0, 1.0);
                    let value = param.preview_plain(target);
                    if value != param.value() {
                        setter.set_parameter(param, value);
                    }
                } else {
                    set_knob_from_pointer(pos, center, param, setter);
                }
                response.mark_changed();
            }
        }

        if response.double_clicked() {
            setter.begin_set_parameter(param);
            setter.set_parameter(param, param.default_plain_value());
            setter.end_set_parameter(param);
            response.mark_changed();
        }

        // Scroll-to-nudge while hovered.
        if response.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll.abs() > 0.0 {
                let step = if shift { 0.005 } else { 0.02 };
                let direction = -scroll.signum();
                setter.begin_set_parameter(param);
                let normalized = param.modulated_normalized_value().clamp(0.0, 1.0);
                let target = (normalized + direction * step).clamp(0.0, 1.0);
                let value = param.preview_plain(target);
                if value != param.value() {
                    setter.set_parameter(param, value);
                }
                setter.end_set_parameter(param);
                response.mark_changed();
            }
        }

        if response.drag_stopped() {
            setter.end_set_parameter(param);
        }

        // Hover tooltip with label + value + reset hint.
        let value_string = param
            .normalized_value_to_string(param.modulated_normalized_value().clamp(0.0, 1.0), false);
        response = response.on_hover_text(format!(
            "{label}: {value_string}\nShift+drag = fine · scroll = nudge · dbl-click = default"
        ));

        // --- painting -------------------------------------------------------

        let normalized = param.modulated_normalized_value().clamp(0.0, 1.0);
        let angle = MIN_ANGLE + normalized * (MAX_ANGLE - MIN_ANGLE);
        let painter = ui.painter();

        painter.circle_filled(center, radius + 4.0, colors.rim);
        painter.circle_filled(center, radius, colors.face);
        painter.circle_stroke(center, radius + 0.5, egui::Stroke::new(1.1_f32, colors.ring_stroke));

        // Brighten the track slightly when hovered/active for affordance.
        let track_color = if response.hovered() || response.dragged() {
            egui::Color32::from_rgb(
                colors.track.r().saturating_add(40),
                colors.track.g().saturating_add(40),
                colors.track.b().saturating_add(40),
            )
        } else {
            colors.track
        };
        painter.add(egui::Shape::line(
            arc_points(center, radius - 3.0, MIN_ANGLE, MAX_ANGLE),
            egui::Stroke::new(2.0_f32, track_color),
        ));
        painter.add(egui::Shape::line(
            arc_points(center, radius - 3.0, MIN_ANGLE, angle),
            egui::Stroke::new(2.4_f32, accent),
        ));
        painter.line_segment(
            [center, center + egui::vec2(angle.cos(), angle.sin()) * (radius - 6.5)],
            egui::Stroke::new(2.2_f32, accent),
        );
        painter.circle_filled(center, 2.8, colors.pivot);

        painter.text(
            egui::pos2(rect.center().x, knob_rect.bottom() + 2.0),
            egui::Align2::CENTER_TOP,
            label,
            egui::FontId::proportional(10.5),
            colors.label,
        );
        painter.text(
            egui::pos2(rect.center().x, knob_rect.bottom() + 15.0),
            egui::Align2::CENTER_TOP,
            param.normalized_value_to_string(normalized, true),
            egui::FontId::proportional(9.5),
            colors.value,
        );

        response
    }

    /// Dial face / track colors for [`draw_knob_with_colors`]. Defaults to a
    /// neutral dark scheme that works with any accent.
    #[derive(Clone, Copy)]
    pub struct KnobColors {
        pub rim: egui::Color32,
        pub face: egui::Color32,
        pub ring_stroke: egui::Color32,
        pub track: egui::Color32,
        pub pivot: egui::Color32,
        pub label: egui::Color32,
        pub value: egui::Color32,
    }

    impl Default for KnobColors {
        fn default() -> Self {
            Self {
                rim: egui::Color32::from_rgb(12, 8, 30),
                face: egui::Color32::from_rgb(30, 18, 60),
                ring_stroke: egui::Color32::from_rgb(88, 60, 130),
                track: egui::Color32::from_rgb(54, 36, 92),
                pivot: egui::Color32::from_rgb(226, 210, 255),
                label: egui::Color32::from_rgb(214, 200, 248),
                value: egui::Color32::from_rgb(160, 214, 228),
            }
        }
    }

    fn set_knob_from_pointer(
        pointer: egui::Pos2,
        center: egui::Pos2,
        param: &FloatParam,
        setter: &ParamSetter,
    ) {
        let angle = (pointer.y - center.y).atan2(pointer.x - center.x);
        let normalized = ((angle - MIN_ANGLE) / (MAX_ANGLE - MIN_ANGLE)).clamp(0.0, 1.0);
        let value = param.preview_plain(normalized);
        if value != param.value() {
            setter.set_parameter(param, value);
        }
    }

    fn arc_points(
        center: egui::Pos2,
        radius: f32,
        from_angle: f32,
        to_angle: f32,
    ) -> Vec<egui::Pos2> {
        let span = (to_angle - from_angle).max(0.0);
        let steps = (span * 16.0).max(8.0) as usize;
        (0..=steps)
            .map(|i| {
                let t = i as f32 / steps as f32;
                let angle = from_angle + span * t;
                center + egui::vec2(angle.cos(), angle.sin()) * radius
            })
            .collect()
    }

    /// Minimum plate height for a stage panel that opts in with
    /// [`draw_group_filled`].
    pub const PANEL_HEIGHT: f32 = 210.0;

    /// Draw a labeled panel (group) with an accent border and a title.
    ///
    /// The frame hugs its controls; [`draw_group_filled`] is the version that
    /// grows to a shared plate height so neighbouring panels line up.
    pub fn draw_group(
        ui: &mut egui::Ui,
        title: &str,
        accent: egui::Color32,
        add_controls: impl FnOnce(&mut egui::Ui),
    ) {
        draw_group_stretched(ui, title, accent, None, add_controls);
    }

    /// Draw a stage panel with an explicit minimum height, for boxes whose rows
    /// want more or less plate than the default.
    pub fn draw_group_filled(
        ui: &mut egui::Ui,
        title: &str,
        accent: egui::Color32,
        min_height: f32,
        add_controls: impl FnOnce(&mut egui::Ui),
    ) {
        draw_group_stretched(ui, title, accent, Some(min_height), add_controls);
    }

    fn draw_group_stretched(
        ui: &mut egui::Ui,
        title: &str,
        accent: egui::Color32,
        min_height: Option<f32>,
        add_controls: impl FnOnce(&mut egui::Ui),
    ) {
        const INNER_MARGIN: i8 = 8;
        let panel = egui::Frame::default()
            .fill(egui::Color32::from_rgb(17, 13, 46))
            .stroke(egui::Stroke::new(1.3_f32, accent))
            .inner_margin(egui::Margin::same(INNER_MARGIN))
            .corner_radius(egui::CornerRadius::same(10))
            .show(ui, |ui| {
                if let Some(min_height) = min_height {
                    let inner = min_height - 2.0 * f32::from(INNER_MARGIN);
                    ui.set_min_height(inner.max(0.0));
                }
                // Panels fill their column/row so a lone stage box is not a
                // narrow strip with labels spilling out of the plate.
                ui.set_min_width(ui.available_width());
                ui.label(egui::RichText::new(title).strong().color(accent).size(13.0));
                ui.add_space(2.0);
                add_controls(ui);
                ui.min_rect().bottom()
            });
        vent_spare_space(ui, &panel, accent);
    }

    /// A plate taller than its controls gets a faint vent grille instead of a
    /// blind void: the filigree reads as hardware rather than missing content.
    fn vent_spare_space(ui: &egui::Ui, panel: &egui::InnerResponse<f32>, accent: egui::Color32) {
        let rect = panel.response.rect;
        let spare = rect.bottom() - panel.inner;
        if spare < 34.0 {
            return;
        }
        let painter = ui.painter().with_clip_rect(rect);
        let line = accent.gamma_multiply(0.07);
        let width = rect.shrink(20.0);
        let mut y = panel.inner + 14.0;
        while y < rect.bottom() - 12.0 {
            painter.line_segment(
                [egui::pos2(width.left(), y), egui::pos2(width.right(), y)],
                egui::Stroke::new(1.0_f32, line),
            );
            y += 7.0;
        }
    }

    /// Accent-colored toggle button bound to a `BoolParam`. The two labels are
    /// shown depending on the current value.
    pub fn draw_toggle_button(
        ui: &mut egui::Ui,
        setter: &ParamSetter,
        param: &BoolParam,
        off_label: &str,
        on_label: &str,
        accent: egui::Color32,
        width: f32,
    ) {
        let on = param.value();
        let text = if on { on_label } else { off_label };
        let fill = if on { accent } else { egui::Color32::from_rgb(34, 20, 64) };
        let text_color = if on {
            egui::Color32::from_rgb(16, 8, 32)
        } else {
            egui::Color32::from_rgb(220, 206, 255)
        };
        let button = egui::Button::new(egui::RichText::new(text).size(11.0).color(text_color))
            .fill(fill)
            .stroke(egui::Stroke::new(1.0_f32, accent))
            .corner_radius(egui::CornerRadius::same(8));
        if ui.add_sized([width, 22.0], button).clicked() {
            setter.begin_set_parameter(param);
            setter.set_parameter(param, !on);
            setter.end_set_parameter(param);
        }
    }

    /// Convenience wrapper for two-mode toggles.
    pub fn draw_mode_toggle(
        ui: &mut egui::Ui,
        setter: &ParamSetter,
        param: &BoolParam,
        off_label: &str,
        on_label: &str,
        accent: egui::Color32,
    ) {
        draw_toggle_button(ui, setter, param, off_label, on_label, accent, 116.0);
    }

    /// Small read-only status chip showing a label and a value.
    pub fn draw_status_chip(ui: &mut egui::Ui, label: &str, value: &str, accent: egui::Color32) {
        egui::Frame::default()
            .fill(egui::Color32::from_rgba_premultiplied(17, 13, 46, 200))
            .stroke(egui::Stroke::new(1.0_f32, accent))
            .inner_margin(egui::Margin::symmetric(7, 4))
            .corner_radius(egui::CornerRadius::same(8))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(label)
                            .size(10.0)
                            .color(egui::Color32::from_rgb(180, 200, 230)),
                    );
                    ui.label(egui::RichText::new(value).strong().size(10.0).color(accent));
                });
            });
    }
}
