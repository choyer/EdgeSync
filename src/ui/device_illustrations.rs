//! Realistic head-on front-elevation illustrations for all compatible Garmin Edge
//! cycling computers, matched automatically from `GarminDevice.xml` or USB model names.
//!
//! Each family uses true-to-life hardware proportions, bezel geometry, button
//! placements (side, bottom-edge, or front-chin), branding placement, and either
//! classic monochrome LCD/MIP or modern color display styling.

use egui::{
    Align2, Color32, CornerRadius, FontId, Painter, Pos2, Rect, Sense, Shape, Stroke, StrokeKind,
    pos2, vec2,
};
use fastframe_ui::tokens;

/// Visual telemetry state rendered inside a device's screen.
#[derive(Clone, Copy, Debug)]
pub enum OutlineMode {
    Connected {
        new_rides: usize,
        synced_rides: usize,
        total_rides: usize,
        syncing: bool,
    },
    Unmounted,
    #[cfg(test)]
    Disconnected,
}

/// All compatible Garmin Edge models with dedicated head-on hardware illustrations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EdgeModel {
    Edge20,
    Edge25,
    Edge130,
    Edge130Plus,
    Edge200,
    Edge500,
    Edge510,
    Edge520,
    Edge520Plus,
    Edge530,
    Edge540 { solar: bool },
    Edge800,
    Edge810,
    Edge820,
    EdgeExplore820,
    Edge830,
    Edge840 { solar: bool },
    Edge1000,
    EdgeExplore1000,
    Edge1030,
    Edge1030Plus,
    Edge1040 { solar: bool },
    Edge1050,
    EdgeTouring,
    EdgeExplore,
    EdgeExplore2,
}

impl EdgeModel {
    /// Every distinct variant, used by tests to verify all illustrations render cleanly.
    #[cfg(test)]
    pub const ALL: &'static [Self] = &[
        Self::Edge20,
        Self::Edge25,
        Self::Edge130,
        Self::Edge130Plus,
        Self::Edge200,
        Self::Edge500,
        Self::Edge510,
        Self::Edge520,
        Self::Edge520Plus,
        Self::Edge530,
        Self::Edge540 { solar: false },
        Self::Edge540 { solar: true },
        Self::Edge800,
        Self::Edge810,
        Self::Edge820,
        Self::EdgeExplore820,
        Self::Edge830,
        Self::Edge840 { solar: false },
        Self::Edge840 { solar: true },
        Self::Edge1000,
        Self::EdgeExplore1000,
        Self::Edge1030,
        Self::Edge1030Plus,
        Self::Edge1040 { solar: false },
        Self::Edge1040 { solar: true },
        Self::Edge1050,
        Self::EdgeTouring,
        Self::EdgeExplore,
        Self::EdgeExplore2,
    ];

    /// Detects the hardware model from a `GarminDevice.xml` `<Description>` or `lsblk` model string.
    #[must_use]
    pub fn from_device_name(name: &str) -> Self {
        let lower = name.to_ascii_lowercase();
        let plus = lower.contains("plus") || lower.contains('+');
        let solar = lower.contains("solar");
        let explore = lower.contains("explore");

        // Match most-specific model numbers first so "1030" never matches "30",
        // "820" never matches "20", "130" never matches "30", etc.
        if contains_token(&lower, "1050") {
            Self::Edge1050
        } else if contains_token(&lower, "1040") {
            Self::Edge1040 { solar }
        } else if contains_token(&lower, "1030") {
            if plus {
                Self::Edge1030Plus
            } else {
                Self::Edge1030
            }
        } else if contains_token(&lower, "1000") {
            if explore {
                Self::EdgeExplore1000
            } else {
                Self::Edge1000
            }
        } else if contains_token(&lower, "840") {
            Self::Edge840 { solar }
        } else if contains_token(&lower, "830") {
            Self::Edge830
        } else if contains_token(&lower, "820") {
            if explore {
                Self::EdgeExplore820
            } else {
                Self::Edge820
            }
        } else if contains_token(&lower, "810") {
            Self::Edge810
        } else if contains_token(&lower, "800") {
            Self::Edge800
        } else if contains_token(&lower, "540") {
            Self::Edge540 { solar }
        } else if contains_token(&lower, "530") {
            Self::Edge530
        } else if contains_token(&lower, "520") {
            if plus {
                Self::Edge520Plus
            } else {
                Self::Edge520
            }
        } else if contains_token(&lower, "510") {
            Self::Edge510
        } else if contains_token(&lower, "500") {
            Self::Edge500
        } else if contains_token(&lower, "200") {
            Self::Edge200
        } else if contains_token(&lower, "130") {
            if plus {
                Self::Edge130Plus
            } else {
                Self::Edge130
            }
        } else if lower.contains("touring") {
            Self::EdgeTouring
        } else if explore {
            if contains_token(&lower, "2") {
                Self::EdgeExplore2
            } else {
                Self::EdgeExplore
            }
        } else if contains_token(&lower, "25") {
            Self::Edge25
        } else if contains_token(&lower, "20") {
            Self::Edge20
        } else {
            Self::Edge500
        }
    }
}

/// Checks whether `haystack` contains `token` bounded by non-ASCII-digit characters.
fn contains_token(haystack: &str, token: &str) -> bool {
    let bytes = haystack.as_bytes();
    let tlen = token.len();
    for (idx, _) in haystack.match_indices(token) {
        let before_ok = idx == 0 || !bytes[idx - 1].is_ascii_digit();
        let after_idx = idx + tlen;
        let after_ok = after_idx >= bytes.len() || !bytes[after_idx].is_ascii_digit();
        if before_ok && after_ok {
            return true;
        }
    }
    false
}

/// Shared theme-aware material palette for drawing Garmin hardware shells & displays.
struct Palette {
    is_connected: bool,
    usb_attached: bool,
    dark: bool,
    outline: Color32,
    line_muted: Color32,
    accent: Color32,
    success: Color32,
    shell_dark: Color32,
    shell_silver: Color32,
    shell_slate: Color32,
    glass_black: Color32,
    visor_ink: Color32,
    mono_lcd_fill: Color32,
    mono_lcd_ink: Color32,
    color_lcd_fill: Color32,
    color_lcd_ink: Color32,
    solar_tint: Color32,
}

impl Palette {
    fn from_ui(ui: &egui::Ui, mode: OutlineMode) -> Self {
        let theme = tokens(ui.ctx());
        let colors = &theme.colors;
        let is_connected = matches!(mode, OutlineMode::Connected { .. });
        let is_unmounted = matches!(mode, OutlineMode::Unmounted);
        let usb_attached = is_connected || is_unmounted;

        let outline = if is_connected {
            colors.foreground
        } else if is_unmounted {
            colors.warning.background
        } else {
            colors.muted_foreground.gamma_multiply(0.65)
        };
        let line_muted = if is_connected {
            colors.muted_foreground.gamma_multiply(0.85)
        } else {
            colors.border
        };
        let accent = if is_connected {
            colors.primary.background
        } else if is_unmounted {
            colors.warning.background
        } else {
            colors.muted_foreground.gamma_multiply(0.45)
        };

        let shell_dark = if is_connected {
            if colors.dark {
                Color32::from_rgb(0x23, 0x27, 0x2f)
            } else {
                Color32::from_rgb(0x30, 0x35, 0x3e)
            }
        } else {
            colors.secondary.background.gamma_multiply(0.28)
        };
        let shell_silver = if is_connected {
            if colors.dark {
                Color32::from_rgb(0xb4, 0xbc, 0xc8)
            } else {
                Color32::from_rgb(0xd4, 0xda, 0xe2)
            }
        } else {
            colors.secondary.background.gamma_multiply(0.32)
        };
        let shell_slate = if is_connected {
            colors.secondary.background.gamma_multiply(0.85)
        } else {
            colors.secondary.background.gamma_multiply(0.28)
        };
        let glass_black = if is_connected {
            if colors.dark {
                Color32::from_rgb(0x13, 0x16, 0x1b)
            } else {
                Color32::from_rgb(0x1d, 0x22, 0x2a)
            }
        } else {
            colors.background.gamma_multiply(0.65)
        };
        let visor_ink = if is_connected {
            Color32::from_rgb(0xd8, 0xde, 0xe9)
        } else {
            line_muted
        };
        let mono_lcd_fill = if is_connected {
            if colors.dark {
                Color32::from_rgb(0x25, 0x2f, 0x36)
            } else {
                Color32::from_rgb(0xd5, 0xdf, 0xd4)
            }
        } else {
            colors.secondary.background.gamma_multiply(0.18)
        };
        let mono_lcd_ink = if is_connected {
            if colors.dark {
                Color32::from_rgb(0xe5, 0xec, 0xf2)
            } else {
                Color32::from_rgb(0x16, 0x1e, 0x24)
            }
        } else {
            line_muted
        };
        let color_lcd_fill = if is_connected {
            if colors.dark {
                Color32::from_rgb(0x19, 0x22, 0x2d)
            } else {
                Color32::from_rgb(0xee, 0xf3, 0xf8)
            }
        } else {
            colors.secondary.background.gamma_multiply(0.18)
        };
        let color_lcd_ink = if is_connected {
            if colors.dark {
                Color32::from_rgb(0xf0, 0xf5, 0xfa)
            } else {
                Color32::from_rgb(0x14, 0x1b, 0x24)
            }
        } else {
            line_muted
        };
        let solar_tint = if is_connected {
            Color32::from_rgb(0x8a, 0x45, 0x28)
        } else {
            line_muted.gamma_multiply(0.5)
        };

        Self {
            is_connected,
            usb_attached,
            dark: colors.dark,
            outline,
            line_muted,
            accent,
            success: colors.success.background,
            shell_dark,
            shell_silver,
            shell_slate,
            glass_black,
            visor_ink,
            mono_lcd_fill,
            mono_lcd_ink,
            color_lcd_fill,
            color_lcd_ink,
            solar_tint,
        }
    }
}

/// Paints a generic muted shadow silhouette representing an unknown / disconnected cycling computer.
pub fn paint_unknown_device_shadow(ui: &mut egui::Ui) {
    let theme = tokens(ui.ctx());
    let colors = &theme.colors;
    let canvas_size = vec2(96.0, 78.0);
    let (rect, _resp) = ui.allocate_exact_size(canvas_size, Sense::hover());
    let p = ui.painter_at(rect);

    let cx = rect.center().x;
    let body = Rect::from_center_size(pos2(cx, rect.center().y - 2.0), vec2(54.0, 68.0));

    // Soft ambient shadow beneath the silhouette
    let shadow_col = if colors.dark {
        Color32::from_rgba_unmultiplied(0, 0, 0, 70)
    } else {
        Color32::from_rgba_unmultiplied(0, 0, 0, 26)
    };
    p.rect_filled(
        Rect::from_center_size(pos2(cx, body.bottom() + 3.5), vec2(44.0, 5.0)),
        CornerRadius::same(3),
        shadow_col,
    );

    // Subtle side button nubs on the silhouette
    let shell_fill = colors
        .muted_foreground
        .gamma_multiply(if colors.dark { 0.13 } else { 0.11 });
    let nub_col = colors.muted_foreground.gamma_multiply(0.24);
    for dy in [-12.0_f32, 10.0] {
        p.rect_filled(
            Rect::from_center_size(
                pos2(body.left() - 1.5, body.center().y + dy),
                vec2(3.0, 9.0),
            ),
            CornerRadius::same(1),
            nub_col,
        );
        p.rect_filled(
            Rect::from_center_size(
                pos2(body.right() + 1.5, body.center().y + dy),
                vec2(3.0, 9.0),
            ),
            CornerRadius::same(1),
            nub_col,
        );
    }

    // Generic rounded bike-computer shadow body
    p.rect_filled(body, CornerRadius::same(10), shell_fill);

    // Dashed perimeter outline denoting a placeholder / unknown device
    let dash_stroke = Stroke::new(1.2, colors.muted_foreground.gamma_multiply(0.42));
    paint_dashed_rect(&p, body.shrink(0.5), 4.5, 3.5, dash_stroke);

    // Recessed generic screen area
    let screen = Rect::from_min_max(
        pos2(body.left() + 8.0, body.top() + 10.0),
        pos2(body.right() - 8.0, body.bottom() - 16.0),
    );
    p.rect_filled(
        screen,
        CornerRadius::same(4),
        colors
            .muted_foreground
            .gamma_multiply(if colors.dark { 0.16 } else { 0.12 }),
    );

    // Subtle '?' glyph inside the shadow display
    p.text(
        screen.center(),
        Align2::CENTER_CENTER,
        "?",
        FontId::proportional(20.0),
        colors.muted_foreground.gamma_multiply(0.55),
    );

    // Faint generic bottom chin bar
    p.rect_filled(
        Rect::from_center_size(pos2(cx, body.bottom() - 8.0), vec2(18.0, 3.0)),
        CornerRadius::same(2),
        colors.muted_foreground.gamma_multiply(0.22),
    );
}

fn paint_dashed_rect(p: &Painter, r: Rect, dash: f32, gap: f32, stroke: Stroke) {
    let inset = 6.0;
    let draw_edge = |a: Pos2, b: Pos2| {
        let delta = b - a;
        let len = delta.length();
        if len <= 0.0 {
            return;
        }
        let dir = delta / len;
        let mut t = 0.0;
        while t < len {
            let end = (t + dash).min(len);
            p.line_segment([a + dir * t, a + dir * end], stroke);
            t += dash + gap;
        }
    };
    draw_edge(
        pos2(r.left() + inset, r.top()),
        pos2(r.right() - inset, r.top()),
    );
    draw_edge(
        pos2(r.left() + inset, r.bottom()),
        pos2(r.right() - inset, r.bottom()),
    );
    draw_edge(
        pos2(r.left(), r.top() + inset),
        pos2(r.left(), r.bottom() - inset),
    );
    draw_edge(
        pos2(r.right(), r.top() + inset),
        pos2(r.right(), r.bottom() - inset),
    );
}

/// Paints a realistic head-on front illustration for the given Garmin Edge model.
pub fn paint_edge_device(ui: &mut egui::Ui, model: EdgeModel, mode: OutlineMode) {
    let pal = Palette::from_ui(ui, mode);
    let canvas_h = match model {
        EdgeModel::Edge20 | EdgeModel::Edge25 => 88.0,
        EdgeModel::Edge130 | EdgeModel::Edge130Plus => 112.0,
        EdgeModel::Edge200 | EdgeModel::Edge500 | EdgeModel::Edge520 | EdgeModel::Edge520Plus => {
            120.0
        }
        _ => 128.0,
    };
    let canvas_size = vec2(114.0, canvas_h);
    let (rect, _resp) = ui.allocate_exact_size(canvas_size, Sense::hover());
    let p = ui.painter_at(rect);

    match model {
        EdgeModel::Edge20 => paint_edge_20_25(&p, rect, &pal, mode, "EDGE 20"),
        EdgeModel::Edge25 => paint_edge_20_25(&p, rect, &pal, mode, "EDGE 25"),
        EdgeModel::Edge130 => paint_edge_130(&p, rect, &pal, mode, false),
        EdgeModel::Edge130Plus => paint_edge_130(&p, rect, &pal, mode, true),
        EdgeModel::Edge200 => paint_edge_200(&p, rect, &pal, mode),
        EdgeModel::Edge500 => paint_edge_500(&p, rect, &pal, mode),
        EdgeModel::Edge510 => paint_edge_510(&p, rect, &pal, mode),
        EdgeModel::Edge520 => paint_edge_520(&p, rect, &pal, mode, false),
        EdgeModel::Edge520Plus => paint_edge_520(&p, rect, &pal, mode, true),
        EdgeModel::Edge530 => paint_edge_530_830(&p, rect, &pal, mode, true),
        EdgeModel::Edge830 => paint_edge_530_830(&p, rect, &pal, mode, false),
        EdgeModel::Edge540 { solar } => paint_edge_540_840(&p, rect, &pal, mode, solar),
        EdgeModel::Edge840 { solar } => paint_edge_540_840(&p, rect, &pal, mode, solar),
        EdgeModel::Edge800 => {
            paint_edge_800_810_touring(&p, rect, &pal, mode, Classic800Kind::E800)
        }
        EdgeModel::Edge810 => {
            paint_edge_800_810_touring(&p, rect, &pal, mode, Classic800Kind::E810)
        }
        EdgeModel::EdgeTouring => {
            paint_edge_800_810_touring(&p, rect, &pal, mode, Classic800Kind::Touring)
        }
        EdgeModel::Edge820 => paint_edge_820(&p, rect, &pal, mode, false),
        EdgeModel::EdgeExplore820 => paint_edge_820(&p, rect, &pal, mode, true),
        EdgeModel::Edge1000 => paint_edge_1000(&p, rect, &pal, mode, false),
        EdgeModel::EdgeExplore1000 => paint_edge_1000(&p, rect, &pal, mode, true),
        EdgeModel::Edge1030 => paint_edge_1030_1040_1050(&p, rect, &pal, mode, FlagshipKind::E1030),
        EdgeModel::Edge1030Plus => {
            paint_edge_1030_1040_1050(&p, rect, &pal, mode, FlagshipKind::E1030Plus)
        }
        EdgeModel::Edge1040 { solar } => {
            paint_edge_1030_1040_1050(&p, rect, &pal, mode, FlagshipKind::E1040 { solar })
        }
        EdgeModel::Edge1050 => paint_edge_1030_1040_1050(&p, rect, &pal, mode, FlagshipKind::E1050),
        EdgeModel::EdgeExplore => paint_edge_explore(&p, rect, &pal, mode, false),
        EdgeModel::EdgeExplore2 => paint_edge_explore(&p, rect, &pal, mode, true),
    }
}

// =============================================================================
// 1. Edge 20 / Edge 25 — Ultra-compact nearly-square 4-button GPS (40 x 42 mm)
// =============================================================================
fn paint_edge_20_25(p: &Painter, rect: Rect, pal: &Palette, mode: OutlineMode, tag: &str) {
    let cx = rect.center().x;
    let body = Rect::from_center_size(rect.center(), vec2(78.0, 82.0));

    // 4 chunky lateral side buttons (2 left, 2 right)
    draw_side_buttons(
        p,
        body,
        pal,
        &[(0.34, 14.0), (0.68, 14.0)],
        &[(0.34, 14.0), (0.68, 14.0)],
    );

    // Matte-black outer octagonal-rounded casing
    p.rect(
        body,
        CornerRadius::same(13),
        pal.shell_dark,
        Stroke::new(1.5, pal.outline),
        StrokeKind::Middle,
    );
    // Inner stepped black bezel lens
    let bezel = body.shrink(5.5);
    p.rect(
        bezel,
        CornerRadius::same(9),
        pal.glass_black,
        Stroke::new(0.9, pal.line_muted.gamma_multiply(0.7)),
        StrokeKind::Middle,
    );

    // Upper micro model label
    p.text(
        pos2(cx, bezel.top() + 6.5),
        Align2::CENTER_CENTER,
        tag,
        FontId::monospace(6.2),
        pal.visor_ink.gamma_multiply(0.85),
    );

    // Compact square monochrome LCD (0.9" x 0.9")
    let screen = Rect::from_min_max(
        pos2(cx - 23.0, bezel.top() + 12.0),
        pos2(cx + 23.0, bezel.bottom() - 13.5),
    );
    paint_screen_contents(p, screen, pal, mode, false, true);

    // GARMIN wordmark centered along lower chin
    p.text(
        pos2(cx, bezel.bottom() - 6.5),
        Align2::CENTER_CENTER,
        "GARMIN",
        FontId::monospace(7.6),
        pal.visor_ink.gamma_multiply(0.95),
    );
}

// =============================================================================
// 2. Edge 130 / 130 Plus — Compact chamfered-corner 5-button MIP (41 x 63 mm)
// =============================================================================
fn paint_edge_130(p: &Painter, rect: Rect, pal: &Palette, mode: OutlineMode, is_plus: bool) {
    let cx = rect.center().x;
    let body = Rect::from_center_size(rect.center(), vec2(70.0, 108.0));

    // 5 edge buttons: 3 left (Power, Up, Down), 1 upper-right (Enter), 2 bottom edge (Lap, Start)
    draw_side_buttons(
        p,
        body,
        pal,
        &[(0.22, 11.0), (0.48, 12.0), (0.72, 12.0)],
        &[(0.32, 12.0)],
    );
    draw_bottom_edge_buttons(p, body, pal, 14.0);

    // Signature chamfered octagonal outer body
    let outer_poly = chamfered_rect_points(body, 9.0);
    p.add(Shape::convex_polygon(
        outer_poly,
        pal.shell_dark,
        Stroke::new(1.5, pal.outline),
    ));

    // Flush inner dark glass face
    let glass = body.shrink(4.5);
    let inner_poly = chamfered_rect_points(glass, 6.0);
    p.add(Shape::convex_polygon(
        inner_poly,
        pal.glass_black,
        Stroke::new(0.85, pal.line_muted.gamma_multiply(0.6)),
    ));

    // Crisp 1.8" high-contrast monochrome MIP screen
    let screen = Rect::from_min_max(
        pos2(glass.left() + 5.5, glass.top() + 8.0),
        pos2(glass.right() - 5.5, glass.bottom() - 22.0),
    );
    paint_screen_contents(p, screen, pal, mode, false, false);

    // Lower matte chin with centered GARMIN logo (plus subtle 130 PLUS label on Plus)
    let chin_y = (screen.bottom() + glass.bottom()) * 0.5 + 1.0;
    p.text(
        pos2(cx, chin_y),
        Align2::CENTER_CENTER,
        "GARMIN",
        FontId::monospace(8.2),
        pal.visor_ink,
    );
    if is_plus {
        p.text(
            pos2(cx, screen.top() - 4.0),
            Align2::CENTER_CENTER,
            "130 PLUS",
            FontId::monospace(5.6),
            pal.visor_ink.gamma_multiply(0.65),
        );
    }
}

// =============================================================================
// 3. Edge 200 — Classic rounded shell + top GARMIN + 2 front chin buttons (48 x 69 mm)
// =============================================================================
fn paint_edge_200(p: &Painter, rect: Rect, pal: &Palette, mode: OutlineMode) {
    let cx = rect.center().x;
    let body = Rect::from_center_size(rect.center(), vec2(80.0, 116.0));

    // 4 side buttons (2 left, 2 right)
    draw_side_buttons(
        p,
        body,
        pal,
        &[(0.32, 12.0), (0.56, 12.0)],
        &[(0.32, 12.0), (0.56, 12.0)],
    );

    // Rounded two-tone outer body (identical footprint to Edge 500)
    p.rect(
        body,
        CornerRadius::same(18),
        pal.shell_slate,
        Stroke::new(1.5, pal.outline),
        StrokeKind::Middle,
    );

    // Dark faceplate wrapping top logo + LCD + lower pill buttons
    let face = body.shrink2(vec2(6.0, 6.5));
    p.rect(
        face,
        CornerRadius::same(13),
        pal.glass_black,
        Stroke::new(1.0, pal.outline.gamma_multiply(0.8)),
        StrokeKind::Middle,
    );

    // Signature top-forehead GARMIN logo (unique to Edge 200!)
    p.text(
        pos2(cx, face.top() + 8.5),
        Align2::CENTER_CENTER,
        "GARMIN",
        FontId::monospace(8.6),
        pal.visor_ink,
    );

    // Monochrome LCD
    let screen = Rect::from_min_max(
        pos2(cx - 25.0, face.top() + 16.0),
        pos2(cx + 25.0, face.bottom() - 24.0),
    );
    paint_screen_contents(p, screen, pal, mode, false, false);

    // Two prominent front-facing lower chin buttons (Lap/Reset left, Start/Stop right)
    draw_front_chin_buttons(p, cx, face.bottom() - 11.5, 24.0, 11.0, 4.0, pal);
}

// =============================================================================
// 4. Edge 500 — Classic two-tone rounded shell + dark upper visor (48 x 69 mm)
// =============================================================================
fn paint_edge_500(p: &Painter, rect: Rect, pal: &Palette, mode: OutlineMode) {
    let cx = rect.center().x;
    let body = Rect::from_center_size(rect.center(), vec2(80.0, 115.0));

    // Four low-profile side buttons (2 left, 2 right)
    draw_side_buttons(
        p,
        body,
        pal,
        &[(0.34, 13.0), (0.61, 14.0)],
        &[(0.34, 13.0), (0.61, 14.0)],
    );

    // Outer two-tone rounded casing shell
    p.rect(
        body,
        CornerRadius::same(18),
        pal.shell_slate,
        Stroke::new(1.5, pal.outline),
        StrokeKind::Middle,
    );
    p.rect_stroke(
        body.shrink(2.8),
        CornerRadius::same(15),
        Stroke::new(0.75, pal.line_muted.gamma_multiply(0.55)),
        StrokeKind::Middle,
    );

    // Signature dark upper visor lens
    let visor = Rect::from_min_max(
        pos2(body.left() + 6.5, body.top() + 6.5),
        pos2(body.right() - 6.5, body.bottom() - 25.0),
    );
    p.rect(
        visor,
        CornerRadius {
            nw: 13,
            ne: 13,
            sw: 10,
            se: 10,
        },
        pal.glass_black,
        Stroke::new(1.0, pal.outline.gamma_multiply(0.85)),
        StrokeKind::Middle,
    );

    // Accent trim line along curved visor-to-chin seam
    p.line_segment(
        [
            pos2(visor.left() + 10.0, visor.bottom() + 2.0),
            pos2(visor.right() - 10.0, visor.bottom() + 2.0),
        ],
        Stroke::new(
            0.85,
            if pal.is_connected {
                pal.accent.gamma_multiply(0.65)
            } else {
                pal.line_muted
            },
        ),
    );

    // Forehead model text
    p.text(
        pos2(cx, visor.top() + 7.0),
        Align2::CENTER_CENTER,
        "EDGE 500",
        FontId::monospace(6.8),
        pal.visor_ink.gamma_multiply(0.92),
    );

    // Silkscreened button index ticks on dark visor
    for y_frac in [0.34f32, 0.61f32] {
        let cy_tick = body.top() + body.height() * y_frac;
        let tick_col = pal.visor_ink.gamma_multiply(0.55);
        p.line_segment(
            [
                pos2(visor.left() + 2.0, cy_tick),
                pos2(visor.left() + 4.5, cy_tick),
            ],
            Stroke::new(1.1, tick_col),
        );
        p.line_segment(
            [
                pos2(visor.right() - 4.5, cy_tick),
                pos2(visor.right() - 2.0, cy_tick),
            ],
            Stroke::new(1.1, tick_col),
        );
    }

    // 4:5 monochrome LCD panel
    let screen = Rect::from_min_max(
        pos2(cx - 26.0, visor.top() + 13.5),
        pos2(cx + 26.0, visor.bottom() - 6.5),
    );
    paint_screen_contents(p, screen, pal, mode, false, false);

    // Centered GARMIN chin wordmark
    let chin_cy = (visor.bottom() + body.bottom()) * 0.5 + 1.0;
    p.text(
        pos2(cx, chin_cy),
        Align2::CENTER_CENTER,
        "GARMIN",
        FontId::monospace(9.2),
        pal.outline,
    );
}

// =============================================================================
// 5. Edge 510 — Tall rounded two-tone touchscreen + dual lower front buttons (52 x 86 mm)
// =============================================================================
fn paint_edge_510(p: &Painter, rect: Rect, pal: &Palette, mode: OutlineMode) {
    let cx = rect.center().x;
    let body = Rect::from_center_size(rect.center(), vec2(74.0, 122.0));

    // Single upper-left power button
    draw_side_buttons(p, body, pal, &[(0.22, 13.0)], &[]);

    // Thick protective outer shell
    p.rect(
        body,
        CornerRadius::same(16),
        pal.shell_slate,
        Stroke::new(1.5, pal.outline),
        StrokeKind::Middle,
    );

    // Glossy dark front glass bezel
    let bezel = Rect::from_min_max(
        pos2(body.left() + 5.5, body.top() + 5.5),
        pos2(body.right() - 5.5, body.bottom() - 21.0),
    );
    p.rect(
        bezel,
        CornerRadius {
            nw: 12,
            ne: 12,
            sw: 7,
            se: 7,
        },
        pal.glass_black,
        Stroke::new(1.0, pal.outline.gamma_multiply(0.8)),
        StrokeKind::Middle,
    );

    // 2.2" recessed color touchscreen
    let screen = Rect::from_min_max(
        pos2(cx - 25.0, bezel.top() + 9.0),
        pos2(cx + 25.0, bezel.bottom() - 15.0),
    );
    paint_screen_contents(p, screen, pal, mode, true, false);

    // GARMIN centered below screen on lower glass strip
    p.text(
        pos2(cx, bezel.bottom() - 7.5),
        Align2::CENTER_CENTER,
        "GARMIN",
        FontId::monospace(8.2),
        pal.visor_ink,
    );

    // Two signature front-facing chin buttons at bottom (Lap left, Start/Stop right)
    draw_front_chin_buttons(p, cx, body.bottom() - 10.5, 25.0, 11.5, 4.0, pal);
}

// =============================================================================
// 6. Edge 520 / 520 Plus — Sleek aero compact 7-button color GPS (49 x 73 mm)
// =============================================================================
fn paint_edge_520(p: &Painter, rect: Rect, pal: &Palette, mode: OutlineMode, is_plus: bool) {
    let cx = rect.center().x;
    let body = Rect::from_center_size(rect.center(), vec2(78.0, 114.0));

    // 7 physical edge buttons: 3 left, 2 right, 2 bottom edge
    draw_side_buttons(
        p,
        body,
        pal,
        &[(0.22, 11.0), (0.48, 12.0), (0.72, 12.0)],
        &[(0.34, 12.0), (0.62, 12.0)],
    );
    draw_bottom_edge_buttons(p, body, pal, 16.0);

    // Aero silver-grey trim shell framing glossy black glass face
    p.rect(
        body,
        CornerRadius::same(13),
        pal.shell_silver,
        Stroke::new(1.4, pal.outline),
        StrokeKind::Middle,
    );

    // Flush black glass lens inset inside silver rim
    let glass = body.shrink(3.5);
    p.rect(
        glass,
        CornerRadius::same(10),
        pal.glass_black,
        Stroke::new(0.9, pal.outline.gamma_multiply(0.7)),
        StrokeKind::Middle,
    );

    // 2.3" vibrant color LCD
    let screen = Rect::from_min_max(
        pos2(glass.left() + 6.5, glass.top() + 9.0),
        pos2(glass.right() - 6.5, glass.bottom() - 18.0),
    );
    paint_screen_contents(p, screen, pal, mode, true, false);

    // Subtle 520+ top label or clean aero forehead
    if is_plus {
        p.text(
            pos2(cx, glass.top() + 4.5),
            Align2::CENTER_CENTER,
            "520 PLUS",
            FontId::monospace(5.5),
            pal.visor_ink.gamma_multiply(0.65),
        );
    }

    // GARMIN wordmark on lower glass chin
    p.text(
        pos2(cx, (screen.bottom() + glass.bottom()) * 0.5 + 0.5),
        Align2::CENTER_CENTER,
        "GARMIN",
        FontId::monospace(8.4),
        pal.visor_ink,
    );
}

// =============================================================================
// 7. Edge 530 (7-button) & Edge 830 (clean-side touch) — Squared flush-glass (50 x 82 mm)
// =============================================================================
fn paint_edge_530_830(
    p: &Painter,
    rect: Rect,
    pal: &Palette,
    mode: OutlineMode,
    has_side_rockers: bool,
) {
    let cx = rect.center().x;
    let body = Rect::from_center_size(rect.center(), vec2(74.0, 122.0));

    if has_side_rockers {
        // Edge 530: 7 buttons (3 left, 2 right, 2 bottom edge)
        draw_side_buttons(
            p,
            body,
            pal,
            &[(0.20, 11.0), (0.47, 13.0), (0.71, 13.0)],
            &[(0.34, 13.0), (0.60, 13.0)],
        );
    } else {
        // Edge 830: clean sides (Power upper-left only) + 2 bottom edge
        draw_side_buttons(p, body, pal, &[(0.20, 11.0)], &[]);
    }
    draw_bottom_edge_buttons(p, body, pal, 16.0);

    // Squared-off modern matte-black casing
    p.rect(
        body,
        CornerRadius::same(9),
        pal.shell_dark,
        Stroke::new(1.5, pal.outline),
        StrokeKind::Middle,
    );

    // Flush edge-to-edge black glass face
    let glass = body.shrink(2.8);
    p.rect(
        glass,
        CornerRadius::same(7),
        pal.glass_black,
        Stroke::new(0.8, pal.line_muted.gamma_multiply(0.5)),
        StrokeKind::Middle,
    );

    // Ambient light sensor dot at top-center
    p.circle_filled(
        pos2(cx, glass.top() + 5.0),
        1.5,
        pal.visor_ink.gamma_multiply(0.35),
    );

    // 2.6" crisp color screen
    let screen = Rect::from_min_max(
        pos2(glass.left() + 4.5, glass.top() + 9.5),
        pos2(glass.right() - 4.5, glass.bottom() - 18.0),
    );
    paint_screen_contents(p, screen, pal, mode, true, false);

    // GARMIN wordmark centered on lower glass chin
    p.text(
        pos2(cx, (screen.bottom() + glass.bottom()) * 0.5 + 0.5),
        Align2::CENTER_CENTER,
        "GARMIN",
        FontId::monospace(8.4),
        pal.visor_ink,
    );
}

// =============================================================================
// 8. Edge 540 / 840 (and Solar variants) — Wider angular aero x40 chassis (57.8 x 85.1 mm)
// =============================================================================
fn paint_edge_540_840(p: &Painter, rect: Rect, pal: &Palette, mode: OutlineMode, solar: bool) {
    let cx = rect.center().x;
    let body = Rect::from_center_size(rect.center(), vec2(84.0, 122.0));

    // Both Edge 540 & 840 have the full 7-button tactile array
    draw_side_buttons(
        p,
        body,
        pal,
        &[(0.20, 11.0), (0.47, 13.0), (0.71, 13.0)],
        &[(0.34, 13.0), (0.60, 13.0)],
    );
    draw_bottom_edge_buttons(p, body, pal, 18.0);

    // Wider, chunkier angular beveled bumper shell
    let outer_poly = chamfered_rect_points(body, 7.5);
    p.add(Shape::convex_polygon(
        outer_poly,
        pal.shell_dark,
        Stroke::new(1.5, pal.outline),
    ));

    // Flush dark glass faceplate
    let glass = body.shrink(3.6);
    p.rect(
        glass,
        CornerRadius::same(7),
        pal.glass_black,
        Stroke::new(0.85, pal.line_muted.gamma_multiply(0.55)),
        StrokeKind::Middle,
    );

    // Power Glass solar photovoltaic border band on Solar variants
    if solar {
        p.rect_stroke(
            glass.shrink(2.2),
            CornerRadius::same(5),
            Stroke::new(2.2, pal.solar_tint.gamma_multiply(0.85)),
            StrokeKind::Inside,
        );
    }

    // Ambient light sensor dot
    p.circle_filled(
        pos2(cx, glass.top() + 5.5),
        1.5,
        pal.visor_ink.gamma_multiply(0.38),
    );

    // 2.6" color display
    let screen = Rect::from_min_max(
        pos2(glass.left() + 6.5, glass.top() + 10.5),
        pos2(glass.right() - 6.5, glass.bottom() - 18.5),
    );
    paint_screen_contents(p, screen, pal, mode, true, false);

    // GARMIN chin logo
    p.text(
        pos2(cx, (screen.bottom() + glass.bottom()) * 0.5 + 0.5),
        Align2::CENTER_CENTER,
        "GARMIN",
        FontId::monospace(8.6),
        pal.visor_ink,
    );
}

// =============================================================================
// 9. Edge 800 / 810 / Touring — Chunky classic wide-bezel touchscreen (51 x 93 mm)
// =============================================================================
#[derive(Clone, Copy)]
enum Classic800Kind {
    E800,
    E810,
    Touring,
}

fn paint_edge_800_810_touring(
    p: &Painter,
    rect: Rect,
    pal: &Palette,
    mode: OutlineMode,
    kind: Classic800Kind,
) {
    let cx = rect.center().x;
    let body = Rect::from_center_size(rect.center(), vec2(72.0, 126.0));

    // Power button on upper-left edge
    draw_side_buttons(p, body, pal, &[(0.20, 12.0)], &[]);

    // Signature wide protective wrap shell (slate/blue-grey on 800, dark on 810, light silver/white on Touring)
    let wrap_fill = match kind {
        Classic800Kind::E800 => pal.shell_slate,
        Classic800Kind::E810 => pal.shell_dark,
        Classic800Kind::Touring => pal.shell_silver,
    };
    p.rect(
        body,
        CornerRadius::same(14),
        wrap_fill,
        Stroke::new(1.5, pal.outline),
        StrokeKind::Middle,
    );

    // Wide recessed inner black faceplate
    let face = Rect::from_min_max(
        pos2(body.left() + 5.5, body.top() + 6.0),
        pos2(body.right() - 5.5, body.bottom() - 22.0),
    );
    p.rect(
        face,
        CornerRadius::same(9),
        pal.glass_black,
        Stroke::new(1.0, pal.outline.gamma_multiply(0.8)),
        StrokeKind::Middle,
    );

    // 2.6" recessed color touchscreen
    let screen = Rect::from_min_max(
        pos2(cx - 24.0, face.top() + 8.5),
        pos2(cx + 24.0, face.bottom() - 15.0),
    );
    paint_screen_contents(p, screen, pal, mode, true, false);

    // GARMIN centered under screen
    p.text(
        pos2(cx, face.bottom() - 7.5),
        Align2::CENTER_CENTER,
        "GARMIN",
        FontId::monospace(8.2),
        pal.visor_ink,
    );

    // Two prominent front-facing lower chin buttons (Lap left, Start/Stop right)
    draw_front_chin_buttons(p, cx, body.bottom() - 11.0, 24.0, 11.0, 4.0, pal);
}

// =============================================================================
// 10. Edge 820 / Explore 820 — Sleek compact buttonless-side touchscreen (49 x 73 mm)
// =============================================================================
fn paint_edge_820(p: &Painter, rect: Rect, pal: &Palette, mode: OutlineMode, is_explore: bool) {
    let cx = rect.center().x;
    let body = Rect::from_center_size(rect.center(), vec2(78.0, 114.0));

    // Clean sides (Power upper-left only) + 2 bottom edge buttons
    draw_side_buttons(p, body, pal, &[(0.22, 11.0)], &[]);
    draw_bottom_edge_buttons(p, body, pal, 16.0);

    // White/silver outer trim on Explore 820, sleek dark-silver on standard 820
    let rim_fill = if is_explore {
        pal.shell_silver
    } else {
        pal.shell_dark
    };
    p.rect(
        body,
        CornerRadius::same(13),
        rim_fill,
        Stroke::new(1.5, pal.outline),
        StrokeKind::Middle,
    );

    let glass = body.shrink(3.2);
    p.rect(
        glass,
        CornerRadius::same(10),
        pal.glass_black,
        Stroke::new(0.85, pal.line_muted.gamma_multiply(0.55)),
        StrokeKind::Middle,
    );

    // Tiny ambient light sensor dot
    p.circle_filled(
        pos2(cx, glass.top() + 5.0),
        1.4,
        pal.visor_ink.gamma_multiply(0.35),
    );

    // 2.3" flush capacitive touchscreen
    let screen = Rect::from_min_max(
        pos2(glass.left() + 5.5, glass.top() + 9.5),
        pos2(glass.right() - 5.5, glass.bottom() - 17.5),
    );
    paint_screen_contents(p, screen, pal, mode, true, false);

    // GARMIN wordmark centered on lower glass chin
    p.text(
        pos2(cx, (screen.bottom() + glass.bottom()) * 0.5 + 0.5),
        Align2::CENTER_CENTER,
        "GARMIN",
        FontId::monospace(8.4),
        pal.visor_ink,
    );
}

// =============================================================================
// 11. Edge 1000 / Explore 1000 — Flagship 3.0" glass + chrome rim + 2 chin buttons (58 x 112 mm)
// =============================================================================
fn paint_edge_1000(p: &Painter, rect: Rect, pal: &Palette, mode: OutlineMode, is_explore: bool) {
    let cx = rect.center().x;
    let body = Rect::from_center_size(rect.center(), vec2(70.0, 128.0));

    // Upper-left power button
    draw_side_buttons(p, body, pal, &[(0.18, 12.0)], &[]);

    // Signature silver/white flagship outer wrap
    let rim_fill = if is_explore {
        pal.shell_silver
    } else {
        pal.shell_silver.gamma_multiply(0.88)
    };
    p.rect(
        body,
        CornerRadius::same(12),
        rim_fill,
        Stroke::new(1.4, pal.outline),
        StrokeKind::Middle,
    );

    // Glossy full-front black faceplate
    let glass = body.shrink(2.8);
    p.rect(
        glass,
        CornerRadius::same(10),
        pal.glass_black,
        Stroke::new(0.85, pal.outline.gamma_multiply(0.75)),
        StrokeKind::Middle,
    );

    // Ambient sensor dot
    p.circle_filled(
        pos2(cx, glass.top() + 4.8),
        1.4,
        pal.visor_ink.gamma_multiply(0.38),
    );

    // 3.0" color touchscreen
    let screen = Rect::from_min_max(
        pos2(glass.left() + 4.5, glass.top() + 9.0),
        pos2(glass.right() - 4.5, glass.bottom() - 25.0),
    );
    paint_screen_contents(p, screen, pal, mode, true, false);

    // GARMIN above bottom front buttons
    p.text(
        pos2(cx, screen.bottom() + 6.5),
        Align2::CENTER_CENTER,
        "GARMIN",
        FontId::monospace(7.6),
        pal.visor_ink.gamma_multiply(0.95),
    );

    // Iconic pair of circular/pill front-facing bottom buttons (Lap left, Start/Stop right)
    draw_front_chin_buttons(p, cx, glass.bottom() - 7.5, 22.0, 8.5, 4.0, pal);
}

// =============================================================================
// 12. Edge 1030 / 1030 Plus / 1040 / 1050 — Large 3.5" flagship touchscreen (58-59 x 114-118 mm)
// =============================================================================
#[derive(Clone, Copy)]
enum FlagshipKind {
    E1030,
    E1030Plus,
    E1040 { solar: bool },
    E1050,
}

fn paint_edge_1030_1040_1050(
    p: &Painter,
    rect: Rect,
    pal: &Palette,
    mode: OutlineMode,
    kind: FlagshipKind,
) {
    let cx = rect.center().x;
    let body = Rect::from_center_size(rect.center(), vec2(72.0, 130.0));

    // Upper-left power button + 2 bottom edge buttons (Lap left, Start/Stop right)
    draw_side_buttons(p, body, pal, &[(0.18, 12.0)], &[]);
    draw_bottom_edge_buttons(p, body, pal, 16.0);

    match kind {
        FlagshipKind::E1050 => {
            // Angular, sculpted modern 1050 octagonal-beveled shell
            let poly = chamfered_rect_points(body, 7.5);
            p.add(Shape::convex_polygon(
                poly,
                pal.shell_dark,
                Stroke::new(1.5, pal.outline),
            ));
        }
        FlagshipKind::E1030 => {
            // Classic Edge 1030 has a recognizable white/silver outer flank shell
            p.rect(
                body,
                CornerRadius::same(11),
                pal.shell_silver,
                Stroke::new(1.4, pal.outline),
                StrokeKind::Middle,
            );
        }
        FlagshipKind::E1030Plus | FlagshipKind::E1040 { .. } => {
            // Stealth matte-black flagship shell
            p.rect(
                body,
                CornerRadius::same(10),
                pal.shell_dark,
                Stroke::new(1.5, pal.outline),
                StrokeKind::Middle,
            );
        }
    }

    // Flush edge-to-edge dark glass front panel
    let glass = body.shrink(2.8);
    p.rect(
        glass,
        CornerRadius::same(8),
        pal.glass_black,
        Stroke::new(0.8, pal.line_muted.gamma_multiply(0.5)),
        StrokeKind::Middle,
    );

    // Solar photovoltaic charging border on 1040 Solar
    if matches!(kind, FlagshipKind::E1040 { solar: true }) {
        p.rect_stroke(
            glass.shrink(2.0),
            CornerRadius::same(6),
            Stroke::new(2.2, pal.solar_tint.gamma_multiply(0.85)),
            StrokeKind::Inside,
        );
    }

    // Top ambient light sensor (plus subtle bell/speaker slot on Edge 1050)
    if matches!(kind, FlagshipKind::E1050) {
        p.line_segment(
            [
                pos2(cx - 7.0, glass.top() + 4.5),
                pos2(cx + 7.0, glass.top() + 4.5),
            ],
            Stroke::new(1.5, pal.visor_ink.gamma_multiply(0.45)),
        );
    } else {
        p.circle_filled(
            pos2(cx, glass.top() + 4.5),
            1.4,
            pal.visor_ink.gamma_multiply(0.35),
        );
    }

    // Expansive 3.5" color touchscreen
    let screen = Rect::from_min_max(
        pos2(glass.left() + 4.0, glass.top() + 8.5),
        pos2(glass.right() - 4.0, glass.bottom() - 16.0),
    );
    paint_screen_contents(p, screen, pal, mode, true, false);

    // Crisp GARMIN logo on slim lower glass chin
    p.text(
        pos2(cx, (screen.bottom() + glass.bottom()) * 0.5 + 0.5),
        Align2::CENTER_CENTER,
        "GARMIN",
        FontId::monospace(8.2),
        pal.visor_ink,
    );
}

// =============================================================================
// 13. Edge Explore / Explore 2 — Smooth white/silver-trim 3.0" touring touchscreen (55 x 105 mm)
// =============================================================================
fn paint_edge_explore(p: &Painter, rect: Rect, pal: &Palette, mode: OutlineMode, is_v2: bool) {
    let cx = rect.center().x;
    let body = Rect::from_center_size(rect.center(), vec2(72.0, 124.0));

    // Upper-left power button + bottom edge buttons
    draw_side_buttons(p, body, pal, &[(0.20, 12.0)], &[]);
    draw_bottom_edge_buttons(p, body, pal, 15.0);

    // Signature light-silver/white smooth rounded shell
    p.rect(
        body,
        CornerRadius::same(14),
        pal.shell_silver,
        Stroke::new(1.4, pal.outline),
        StrokeKind::Middle,
    );

    // Glossy black front glass panel
    let glass = body.shrink(3.6);
    p.rect(
        glass,
        CornerRadius::same(11),
        pal.glass_black,
        Stroke::new(0.85, pal.outline.gamma_multiply(0.7)),
        StrokeKind::Middle,
    );

    // 3.0" color touring touchscreen
    let screen = Rect::from_min_max(
        pos2(glass.left() + 4.5, glass.top() + 8.5),
        pos2(glass.right() - 4.5, glass.bottom() - 17.0),
    );
    paint_screen_contents(p, screen, pal, mode, true, false);

    if is_v2 {
        p.circle_filled(
            pos2(cx, glass.top() + 4.5),
            1.3,
            pal.visor_ink.gamma_multiply(0.35),
        );
    }

    // GARMIN centered on lower black chin
    p.text(
        pos2(cx, (screen.bottom() + glass.bottom()) * 0.5 + 0.5),
        Align2::CENTER_CENTER,
        "GARMIN",
        FontId::monospace(8.2),
        pal.visor_ink,
    );
}

// =============================================================================
// Shared geometry & live screen helpers
// =============================================================================

/// Builds an 8-vertex chamfered rectangle (for Edge 130, 540/840, 1050).
fn chamfered_rect_points(r: Rect, c: f32) -> Vec<Pos2> {
    vec![
        pos2(r.left() + c, r.top()),
        pos2(r.right() - c, r.top()),
        pos2(r.right(), r.top() + c),
        pos2(r.right(), r.bottom() - c),
        pos2(r.right() - c, r.bottom()),
        pos2(r.left() + c, r.bottom()),
        pos2(r.left(), r.bottom() - c),
        pos2(r.left(), r.top() + c),
    ]
}

/// Draws tactile side buttons protruding slightly from the left and right edges of `body`.
fn draw_side_buttons(
    p: &Painter,
    body: Rect,
    pal: &Palette,
    left: &[(f32, f32)],
    right: &[(f32, f32)],
) {
    let btn_w = 3.0;
    let stroke = Stroke::new(1.05, pal.outline);

    for &(y_frac, h) in left {
        let cy = body.top() + body.height() * y_frac;
        let r = Rect::from_min_size(
            pos2(body.left() - btn_w, cy - h * 0.5),
            vec2(btn_w + 2.5, h),
        );
        p.rect(
            r,
            CornerRadius {
                nw: 2,
                sw: 2,
                ne: 0,
                se: 0,
            },
            pal.glass_black,
            stroke,
            StrokeKind::Middle,
        );
    }

    for &(y_frac, h) in right {
        let cy = body.top() + body.height() * y_frac;
        let r = Rect::from_min_size(pos2(body.right() - 2.5, cy - h * 0.5), vec2(btn_w + 2.5, h));
        p.rect(
            r,
            CornerRadius {
                nw: 0,
                sw: 0,
                ne: 2,
                se: 2,
            },
            pal.glass_black,
            stroke,
            StrokeKind::Middle,
        );
    }
}

/// Draws the signature Garmin pair of bottom-edge Lap / Start-Stop buttons.
fn draw_bottom_edge_buttons(p: &Painter, body: Rect, pal: &Palette, btn_w: f32) {
    let btn_h = 2.6;
    let stroke = Stroke::new(1.0, pal.outline);
    let offset = body.width() * 0.24;
    for sign in [-1.0f32, 1.0f32] {
        let cx = body.center().x + sign * offset;
        let r = Rect::from_min_size(
            pos2(cx - btn_w * 0.5, body.bottom() - 1.2),
            vec2(btn_w, btn_h + 1.2),
        );
        p.rect(
            r,
            CornerRadius {
                nw: 0,
                ne: 0,
                sw: 2,
                se: 2,
            },
            pal.glass_black,
            stroke,
            StrokeKind::Middle,
        );
    }
}

/// Draws the classic dual front-facing chin buttons (Lap left, Start/Stop right)
/// used on Edge 200, 510, 800/810/Touring, and 1000.
fn draw_front_chin_buttons(
    p: &Painter,
    cx: f32,
    cy: f32,
    btn_w: f32,
    btn_h: f32,
    gap: f32,
    pal: &Palette,
) {
    let stroke = Stroke::new(0.95, pal.outline.gamma_multiply(0.85));
    let left_rect = Rect::from_center_size(pos2(cx - (btn_w + gap) * 0.5, cy), vec2(btn_w, btn_h));
    let right_rect = Rect::from_center_size(pos2(cx + (btn_w + gap) * 0.5, cy), vec2(btn_w, btn_h));
    let r = CornerRadius::same((btn_h * 0.42).round() as u8);

    for (rect, glyph) in [(left_rect, "↺"), (right_rect, "▶")] {
        p.rect(rect, r, pal.shell_dark, stroke, StrokeKind::Middle);
        p.text(
            rect.center(),
            Align2::CENTER_CENTER,
            glyph,
            FontId::proportional((btn_h * 0.58).clamp(5.5, 7.5)),
            pal.visor_ink.gamma_multiply(0.8),
        );
    }
}

/// Paints the live status bar + activity telemetry grid inside any Edge screen.
///
/// `color_display`: renders modern color-screen top header & accent zone bar vs classic monochrome LCD.
/// `compact`: uses tighter typography for the tiny square Edge 20/25 display.
fn paint_screen_contents(
    p: &Painter,
    screen: Rect,
    pal: &Palette,
    mode: OutlineMode,
    color_display: bool,
    compact: bool,
) {
    let cx = screen.center().x;
    let fill = if color_display {
        pal.color_lcd_fill
    } else {
        pal.mono_lcd_fill
    };
    let ink = if color_display {
        pal.color_lcd_ink
    } else {
        pal.mono_lcd_ink
    };
    let sub = ink.gamma_multiply(0.62);

    p.rect(
        screen,
        CornerRadius::same(2),
        fill,
        Stroke::new(1.0, pal.outline.gamma_multiply(0.75)),
        StrokeKind::Middle,
    );

    let status_h = if compact { 8.0 } else { 9.5 };
    let status_y = screen.top() + status_h;
    let hairline = Stroke::new(0.7, sub.gamma_multiply(0.65));

    // Color-screen models get a crisp dark top status bar + subtle colored accent band
    if color_display && pal.is_connected {
        let bar_rect = Rect::from_min_max(
            pos2(screen.left() + 0.8, screen.top() + 0.8),
            pos2(screen.right() - 0.8, status_y),
        );
        let bar_bg = if pal.dark {
            Color32::from_rgb(0x0f, 0x15, 0x1d)
        } else {
            Color32::from_rgb(0x1f, 0x29, 0x37)
        };
        p.rect_filled(bar_rect, CornerRadius::ZERO, bar_bg);
        p.line_segment(
            [
                pos2(screen.left() + 1.0, status_y),
                pos2(screen.right() - 1.0, status_y),
            ],
            Stroke::new(1.1, pal.accent.gamma_multiply(0.85)),
        );
    } else {
        p.line_segment(
            [
                pos2(screen.left() + 1.5, status_y),
                pos2(screen.right() - 1.5, status_y),
            ],
            hairline,
        );
    }

    // Satellite signal bars (top-left of screen)
    let bar_count = if compact { 3 } else { 4 };
    for i in 0..bar_count {
        let h = 2.0 + i as f32 * 1.15;
        let bx = screen.left() + 3.6 + i as f32 * 2.3;
        let by = status_y - 1.8;
        let col = if pal.is_connected { pal.accent } else { sub };
        p.line_segment([pos2(bx, by), pos2(bx, by - h)], Stroke::new(1.2, col));
    }

    // Mini battery icon (top-right of screen)
    let mbatt_col = if color_display && pal.is_connected {
        Color32::from_rgb(0xe5, 0xec, 0xf2)
    } else {
        ink
    };
    let mbatt = Rect::from_min_size(
        pos2(screen.right() - 10.5, screen.top() + (status_h - 4.0) * 0.5),
        vec2(7.0, 4.0),
    );
    p.rect_stroke(
        mbatt,
        CornerRadius::same(1),
        Stroke::new(0.8, mbatt_col),
        StrokeKind::Middle,
    );
    if pal.usb_attached {
        p.rect_filled(mbatt.shrink(1.0), CornerRadius::ZERO, pal.success);
    }

    // Data field grid: main upper metric + 2 split lower metrics
    let content_h = screen.bottom() - status_y;
    let mid_y = status_y + content_h * 0.54;
    p.line_segment(
        [
            pos2(screen.left() + 1.5, mid_y),
            pos2(screen.right() - 1.5, mid_y),
        ],
        hairline,
    );
    p.line_segment([pos2(cx, mid_y), pos2(cx, screen.bottom() - 1.5)], hairline);

    let main_font = if compact { 8.5 } else { 10.2 };
    let val_font = if compact { 7.0 } else { 8.2 };
    let lbl_font = if compact { 5.2 } else { 5.8 };

    match mode {
        OutlineMode::Connected {
            new_rides,
            synced_rides,
            total_rides,
            syncing,
        } => {
            let main_txt = if syncing {
                "SYNC".to_owned()
            } else if new_rides > 0 {
                format!("{new_rides} NEW")
            } else {
                "READY".to_owned()
            };
            p.text(
                pos2(cx, (status_y + mid_y) * 0.5),
                Align2::CENTER_CENTER,
                main_txt,
                FontId::monospace(main_font),
                if new_rides > 0 || syncing {
                    pal.accent
                } else {
                    ink
                },
            );

            let left_cx = (screen.left() + cx) * 0.5;
            let right_cx = (cx + screen.right()) * 0.5;
            let lower_h = screen.bottom() - mid_y;
            let lbl_y = mid_y + lower_h * 0.28;
            let val_y = mid_y + lower_h * 0.72;

            p.text(
                pos2(left_cx, lbl_y),
                Align2::CENTER_CENTER,
                "SYNC",
                FontId::monospace(lbl_font),
                sub,
            );
            p.text(
                pos2(left_cx, val_y),
                Align2::CENTER_CENTER,
                synced_rides.to_string(),
                FontId::monospace(val_font),
                ink,
            );

            p.text(
                pos2(right_cx, lbl_y),
                Align2::CENTER_CENTER,
                "FIT",
                FontId::monospace(lbl_font),
                sub,
            );
            p.text(
                pos2(right_cx, val_y),
                Align2::CENTER_CENTER,
                total_rides.to_string(),
                FontId::monospace(val_font),
                ink,
            );
        }
        OutlineMode::Unmounted => {
            p.text(
                pos2(cx, (status_y + mid_y) * 0.5),
                Align2::CENTER_CENTER,
                "MOUNT",
                FontId::monospace(main_font - 0.8),
                pal.accent,
            );
            let low_y = (mid_y + screen.bottom()) * 0.5;
            p.text(
                pos2((screen.left() + cx) * 0.5, low_y),
                Align2::CENTER_CENTER,
                "USB",
                FontId::monospace(val_font - 0.8),
                sub,
            );
            p.text(
                pos2((cx + screen.right()) * 0.5, low_y),
                Align2::CENTER_CENTER,
                "FAT",
                FontId::monospace(val_font - 0.8),
                sub,
            );
        }
        #[cfg(test)]
        OutlineMode::Disconnected => {
            p.text(
                pos2(cx, (status_y + mid_y) * 0.5),
                Align2::CENTER_CENTER,
                "OFF",
                FontId::monospace(main_font - 0.8),
                sub,
            );
            let cell_y = (mid_y + screen.bottom()) * 0.5;
            p.line_segment(
                [pos2(screen.left() + 5.0, cell_y), pos2(cx - 4.0, cell_y)],
                Stroke::new(1.0, sub.gamma_multiply(0.5)),
            );
            p.line_segment(
                [pos2(cx + 4.0, cell_y), pos2(screen.right() - 5.0, cell_y)],
                Stroke::new(1.0, sub.gamma_multiply(0.5)),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_every_compatible_edge_device_name() {
        let cases = [
            ("Garmin Edge 20", EdgeModel::Edge20),
            ("Garmin Edge 25", EdgeModel::Edge25),
            ("Garmin Edge 130", EdgeModel::Edge130),
            ("Garmin Edge 130 Plus", EdgeModel::Edge130Plus),
            ("Garmin Edge 200", EdgeModel::Edge200),
            ("Garmin Edge 500", EdgeModel::Edge500),
            ("Garmin Edge 510", EdgeModel::Edge510),
            ("Garmin Edge 520", EdgeModel::Edge520),
            ("Garmin Edge 520 Plus", EdgeModel::Edge520Plus),
            ("Garmin Edge 530", EdgeModel::Edge530),
            ("Garmin Edge 540", EdgeModel::Edge540 { solar: false }),
            ("Garmin Edge 540 Solar", EdgeModel::Edge540 { solar: true }),
            ("Garmin Edge 800", EdgeModel::Edge800),
            ("Garmin Edge 810", EdgeModel::Edge810),
            ("Garmin Edge 820", EdgeModel::Edge820),
            ("Garmin Edge Explore 820", EdgeModel::EdgeExplore820),
            ("Garmin Edge 830", EdgeModel::Edge830),
            ("Garmin Edge 840", EdgeModel::Edge840 { solar: false }),
            ("Garmin Edge 840 Solar", EdgeModel::Edge840 { solar: true }),
            ("Garmin Edge 1000", EdgeModel::Edge1000),
            ("Garmin Edge Explore 1000", EdgeModel::EdgeExplore1000),
            ("Garmin Edge 1030", EdgeModel::Edge1030),
            ("Garmin Edge 1030 Plus", EdgeModel::Edge1030Plus),
            ("Garmin Edge 1040", EdgeModel::Edge1040 { solar: false }),
            (
                "Garmin Edge 1040 Solar",
                EdgeModel::Edge1040 { solar: true },
            ),
            ("Garmin Edge 1050", EdgeModel::Edge1050),
            ("Garmin Edge Touring", EdgeModel::EdgeTouring),
            ("Garmin Edge Touring Plus", EdgeModel::EdgeTouring),
            ("Garmin Edge Explore", EdgeModel::EdgeExplore),
            ("Garmin Edge Explore 2", EdgeModel::EdgeExplore2),
            ("GARMIN Flash", EdgeModel::Edge500),
        ];
        for (name, expected) in cases {
            assert_eq!(
                EdgeModel::from_device_name(name),
                expected,
                "model mismatch for {name:?}"
            );
        }
    }

    #[test]
    fn renders_all_edge_models_without_panicking() {
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(400.0, 400.0),
            )),
            ..Default::default()
        };
        let modes = [
            OutlineMode::Connected {
                new_rides: 3,
                synced_rides: 14,
                total_rides: 17,
                syncing: false,
            },
            OutlineMode::Connected {
                new_rides: 1,
                synced_rides: 0,
                total_rides: 1,
                syncing: true,
            },
            OutlineMode::Unmounted,
            OutlineMode::Disconnected,
        ];

        for &model in EdgeModel::ALL {
            for mode in modes {
                let mut out = ctx.run_ui(input.clone(), |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        paint_edge_device(ui, model, mode);
                    });
                });
                out.textures_delta.clear();
            }
        }

        let mut out = ctx.run_ui(input, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                paint_unknown_device_shadow(ui);
            });
        });
        out.textures_delta.clear();
    }
}
