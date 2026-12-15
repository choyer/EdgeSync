//! Procedural RGBA and PNG app icons for the window, system tray, and notifications.

use std::io::Cursor;
use std::sync::Arc;

use fastframe_ui::Icon;

use crate::activity_icons::ActivityIcon;

const UI_ICON_PREFIX: &str = "bytes://edgesync-lucide/";
const ACTIVITY_ICON_PREFIX: &str = "bytes://edgesync-activity/";
const STAT_ICON_PREFIX: &str = "bytes://edgesync-stat/";

/// Custom fitness metric icons drawn in the same `24x24` `2px` round-stroke style as
/// `fastframe-ui` Lucide icons.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StatIcon {
    Distance,
    Elevation,
    Duration,
    Activities,
}

impl StatIcon {
    #[cfg(test)]
    pub const ALL: &'static [StatIcon] = &[
        StatIcon::Distance,
        StatIcon::Elevation,
        StatIcon::Duration,
        StatIcon::Activities,
    ];

    #[must_use]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Distance => "distance",
            Self::Elevation => "elevation",
            Self::Duration => "duration",
            Self::Activities => "activities",
        }
    }

    #[must_use]
    pub fn from_slug(slug: &str) -> Option<Self> {
        match slug {
            "distance" => Some(Self::Distance),
            "elevation" => Some(Self::Elevation),
            "duration" => Some(Self::Duration),
            "activities" => Some(Self::Activities),
            _ => None,
        }
    }

    #[must_use]
    pub const fn svg(self) -> &'static str {
        match self {
            Self::Distance => include_str!("../assets/icons/stats/distance.svg"),
            Self::Elevation => include_str!("../assets/icons/stats/elevation.svg"),
            Self::Duration => include_str!("../assets/icons/stats/duration.svg"),
            Self::Activities => include_str!("../assets/icons/stats/activities.svg"),
        }
    }
}

/// Registers a persistent `BytesLoader` that serves `fastframe_ui::Icon`'s built-in
/// Lucide SVGs and EdgeSync's custom [`ActivityIcon`] SVGs rendered in white
/// (`#ffffff`) so `fastframe-ui` widgets tint them automatically to match the active theme.
pub fn install_ui_icons(ctx: &egui::Context) {
    ctx.add_bytes_loader(Arc::new(LucideBytesLoader));
}

/// Returns an `egui::Image` referencing a built-in `fastframe_ui::Icon` SVG for use
/// in `Button::icon`, `SidebarMenuItem::icon`, `Empty::icon`, etc.
pub fn ui_icon(icon: Icon) -> egui::Image<'static> {
    egui::Image::new(format!("{UI_ICON_PREFIX}{}.svg", icon.name()))
}

/// Returns an `egui::Image` referencing a custom [`ActivityIcon`] SVG for use
/// in `Button::icon`, activity rows, tooltips, and badges.
pub fn activity_icon(icon: ActivityIcon) -> egui::Image<'static> {
    egui::Image::new(format!("{ACTIVITY_ICON_PREFIX}{}.svg", icon.slug()))
}

/// Returns an `egui::Image` referencing a custom [`StatIcon`] SVG for use in
/// activity summary chips and metric badges.
pub fn stat_icon(icon: StatIcon) -> egui::Image<'static> {
    egui::Image::new(format!("{STAT_ICON_PREFIX}{}.svg", icon.slug()))
}

struct LucideBytesLoader;

impl egui::load::BytesLoader for LucideBytesLoader {
    fn id(&self) -> &str {
        "edgesync-lucide-loader"
    }

    fn load(&self, _ctx: &egui::Context, uri: &str) -> egui::load::BytesLoadResult {
        let raw_svg = if let Some(name) = uri
            .strip_prefix(UI_ICON_PREFIX)
            .and_then(|rest| rest.strip_suffix(".svg"))
        {
            let Some(&icon) = Icon::ALL.iter().find(|i| i.name() == name) else {
                return Err(egui::load::LoadError::NotSupported);
            };
            icon.svg()
        } else if let Some(slug) = uri
            .strip_prefix(ACTIVITY_ICON_PREFIX)
            .and_then(|rest| rest.strip_suffix(".svg"))
        {
            let Some(icon) = ActivityIcon::from_slug(slug) else {
                return Err(egui::load::LoadError::NotSupported);
            };
            icon.svg()
        } else if let Some(slug) = uri
            .strip_prefix(STAT_ICON_PREFIX)
            .and_then(|rest| rest.strip_suffix(".svg"))
        {
            let Some(icon) = StatIcon::from_slug(slug) else {
                return Err(egui::load::LoadError::NotSupported);
            };
            icon.svg()
        } else {
            return Err(egui::load::LoadError::NotSupported);
        };

        // Lucide & EdgeSync activity SVGs use `stroke="currentColor"`; replace with white so
        // egui's image tinting colours the glyph cleanly in light and dark themes.
        let white_svg = raw_svg.replace("stroke=\"currentColor\"", "stroke=\"#ffffff\"");

        Ok(egui::load::BytesPoll::Ready {
            size: None,
            bytes: egui::load::Bytes::Shared(Arc::from(white_svg.into_bytes())),
            mime: Some("image/svg+xml".to_owned()),
        })
    }

    fn forget(&self, _uri: &str) {}

    fn forget_all(&self) {}

    fn byte_size(&self) -> usize {
        0
    }
}

/// Brand accent colour for EdgeSync (sky blue `#0ea5e9`).
pub const BRAND_RGB: [u8; 3] = [0x0e, 0xa5, 0xe9];

/// Pre-rendered 128x128 RGBA PNG generated from `assets/edgesync.svg`.
const EMBEDDED_ICON_PNG: &[u8] = include_bytes!("../assets/edgesync-128.png");

/// Decodes the embedded 128x128 icon PNG into `(width, height, rgba_bytes)`.
fn decode_embedded_icon() -> (usize, usize, Vec<u8>) {
    let mut decoder = png::Decoder::new(Cursor::new(EMBEDDED_ICON_PNG));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::ALPHA);
    if let Ok(mut reader) = decoder.read_info() {
        let mut buf = vec![0u8; reader.output_buffer_size().unwrap_or(0)];
        if let Ok(info) = reader.next_frame(&mut buf) {
            buf.truncate(info.buffer_size());
            if info.color_type == png::ColorType::Rgba {
                return (info.width as usize, info.height as usize, buf);
            }
        }
    }
    (1, 1, vec![0x0e, 0xa5, 0xe9, 0xff])
}

/// Resizes tightly-packed RGBA pixels using bilinear filtering.
fn resize_rgba(src: &[u8], src_w: usize, src_h: usize, dst_size: usize) -> Vec<u8> {
    let dst_size = dst_size.max(1);
    if src_w == dst_size && src_h == dst_size {
        return src.to_vec();
    }
    let mut out = vec![0u8; dst_size * dst_size * 4];
    let scale_x = src_w as f32 / dst_size as f32;
    let scale_y = src_h as f32 / dst_size as f32;

    for dy in 0..dst_size {
        let sy = ((dy as f32 + 0.5) * scale_y - 0.5).clamp(0.0, (src_h - 1) as f32);
        let y0 = sy.floor() as usize;
        let y1 = (y0 + 1).min(src_h - 1);
        let wy = sy - y0 as f32;

        for dx in 0..dst_size {
            let sx = ((dx as f32 + 0.5) * scale_x - 0.5).clamp(0.0, (src_w - 1) as f32);
            let x0 = sx.floor() as usize;
            let x1 = (x0 + 1).min(src_w - 1);
            let wx = sx - x0 as f32;

            let i00 = (y0 * src_w + x0) * 4;
            let i10 = (y0 * src_w + x1) * 4;
            let i01 = (y1 * src_w + x0) * 4;
            let i11 = (y1 * src_w + x1) * 4;
            let di = (dy * dst_size + dx) * 4;

            for c in 0..4 {
                let top = lerp(src[i00 + c] as f32, src[i10 + c] as f32, wx);
                let bot = lerp(src[i01 + c] as f32, src[i11 + c] as f32, wx);
                out[di + c] = lerp(top, bot, wy).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    out
}

/// Renders the EdgeSync app icon as tightly-packed RGBA pixels of `size x size`.
#[must_use]
pub fn app_icon_rgba(size: usize) -> Vec<u8> {
    let (w, h, rgba) = decode_embedded_icon();
    resize_rgba(&rgba, w, h, size)
}

/// Renders a crisp monochrome white Edge-silhouette + upload-arrow template icon
/// for system tray panels that tint icons automatically.
#[must_use]
pub fn tray_template_rgba(size: usize) -> Vec<u8> {
    let size = size.max(1);
    let mut buf = vec![0u8; size * size * 4];
    let s = size as f32;

    for y in 0..size {
        for x in 0..size {
            let nx = (x as f32 + 0.5) / s;
            let ny = (y as f32 + 0.5) / s;

            // Outer Edge body outline (rounded vertical rectangle)
            let outer = rounded_rect_coverage(nx, ny, 0.22, 0.08, 0.56, 0.84, 0.14, s);
            let screen = rounded_rect_coverage(nx, ny, 0.31, 0.17, 0.38, 0.52, 0.06, s);

            // Upward upload arrow inside the cut-out screen
            let shaft = smooth_edge(0.042 - sd_segment(nx, ny, 0.50, 0.56, 0.50, 0.31), s);
            let left_arm = smooth_edge(0.042 - sd_segment(nx, ny, 0.50, 0.31, 0.38, 0.43), s);
            let right_arm = smooth_edge(0.042 - sd_segment(nx, ny, 0.50, 0.31, 0.62, 0.43), s);
            let arrow = shaft.max(left_arm).max(right_arm);

            let body_alpha = (outer * (1.0 - screen)).max(arrow).clamp(0.0, 1.0);
            let idx = (y * size + x) * 4;
            buf[idx] = 255;
            buf[idx + 1] = 255;
            buf[idx + 2] = 255;
            buf[idx + 3] = (body_alpha * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }
    buf
}

/// Returns `egui::IconData` for the window icon.
#[must_use]
pub fn window_icon() -> egui::IconData {
    let size = 128;
    egui::IconData {
        rgba: app_icon_rgba(size),
        width: size as u32,
        height: size as u32,
    }
}

/// Encodes the app icon as a PNG byte buffer for desktop notifications.
#[must_use]
pub fn app_icon_png(size: usize) -> Vec<u8> {
    if size == 128 {
        return EMBEDDED_ICON_PNG.to_vec();
    }
    let rgba = app_icon_rgba(size);
    let mut out = Cursor::new(Vec::new());
    {
        let mut encoder = png::Encoder::new(&mut out, size as u32, size as u32);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        if let Ok(mut writer) = encoder.write_header() {
            let _ = writer.write_image_data(&rgba);
        }
    }
    out.into_inner()
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn smooth_edge(signed_inside: f32, size: f32) -> f32 {
    let aa = 1.2 / size;
    ((signed_inside + aa) / (2.0 * aa)).clamp(0.0, 1.0)
}

#[allow(clippy::too_many_arguments)]
fn rounded_rect_coverage(
    px: f32,
    py: f32,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
    size: f32,
) -> f32 {
    let cx = x + w * 0.5;
    let cy = y + h * 0.5;
    let qx = (px - cx).abs() - (w * 0.5 - radius);
    let qy = (py - cy).abs() - (h * 0.5 - radius);
    let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    let inside = qx.max(qy).min(0.0);
    let sdf = outside + inside - radius;
    smooth_edge(-sdf, size)
}

fn sd_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let pax = px - ax;
    let pay = py - ay;
    let bax = bx - ax;
    let bay = by - ay;
    let denom = bax * bax + bay * bay;
    let h = if denom > 0.0 {
        ((pax * bax + pay * bay) / denom).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let dx = pax - bax * h;
    let dy = pay - bay * h;
    (dx * dx + dy * dy).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_valid_rgba_and_png() {
        let rgba = app_icon_rgba(32);
        assert_eq!(rgba.len(), 32 * 32 * 4);
        let png_bytes = app_icon_png(32);
        assert!(png_bytes.starts_with(&[0x89, b'P', b'N', b'G']));
    }

    #[test]
    fn resolves_builtin_lucide_icons_to_white_svg() {
        use egui::load::BytesLoader as _;
        let ctx = egui::Context::default();
        let loader = LucideBytesLoader;
        let uri = format!("{UI_ICON_PREFIX}{}.svg", Icon::Upload.name());
        let res = loader.load(&ctx, &uri).expect("should load upload icon");
        let egui::load::BytesPoll::Ready { bytes, mime, .. } = res else {
            panic!("expected Ready");
        };
        assert_eq!(mime.as_deref(), Some("image/svg+xml"));
        let svg = std::str::from_utf8(&bytes).expect("utf8 svg");
        assert!(svg.contains("stroke=\"#ffffff\""));
    }

    #[test]
    fn resolves_custom_activity_icons_to_white_svg() {
        use egui::load::BytesLoader as _;
        let ctx = egui::Context::default();
        let loader = LucideBytesLoader;
        for &icon in ActivityIcon::ALL {
            let uri = format!("{ACTIVITY_ICON_PREFIX}{}.svg", icon.slug());
            let res = loader.load(&ctx, &uri).expect("should load activity icon");
            let egui::load::BytesPoll::Ready { bytes, mime, .. } = res else {
                panic!("expected Ready");
            };
            assert_eq!(mime.as_deref(), Some("image/svg+xml"));
            let svg = std::str::from_utf8(&bytes).expect("utf8 svg");
            assert!(svg.contains("stroke=\"#ffffff\""));
        }
    }

    #[test]
    fn resolves_custom_stat_icons_to_white_svg() {
        use egui::load::BytesLoader as _;
        let ctx = egui::Context::default();
        let loader = LucideBytesLoader;
        for &icon in StatIcon::ALL {
            let uri = format!("{STAT_ICON_PREFIX}{}.svg", icon.slug());
            let res = loader.load(&ctx, &uri).expect("should load stat icon");
            let egui::load::BytesPoll::Ready { bytes, mime, .. } = res else {
                panic!("expected Ready");
            };
            assert_eq!(mime.as_deref(), Some("image/svg+xml"));
            let svg = std::str::from_utf8(&bytes).expect("utf8 svg");
            assert!(svg.contains("stroke=\"#ffffff\""));
        }
    }
}
