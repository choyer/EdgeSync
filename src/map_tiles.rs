//! Web Mercator (`EPSG:3857`) slippy-map projection, disk-cached OSM/CARTO/CyclOSM
//! tile fetching, and real-world scale-bar helpers for offline-capable route inspection.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

const TILE_SIZE: f64 = 256.0;
const MIN_ZOOM: u8 = 2;
const MAX_FIT_ZOOM: u8 = 16;
pub const MAX_ZOOM: u8 = 17;
const MAX_LAT: f64 = 85.051_128_78;
const MAX_TILES_PER_VIEW: usize = 16;
const TILE_CACHE_TTL: Duration = Duration::from_secs(14 * 24 * 60 * 60);
const MAX_TILE_DIMENSION: u32 = 1024;
const USER_AGENT: &str = concat!(
    "EdgeSync/",
    env!("CARGO_PKG_VERSION"),
    " (+https://github.com/choyer/EdgeSync)"
);

static TILE_TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// User-selectable map basemap mode for the Activity Analysis route card.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MapTileStyle {
    /// Theme-matched OSM basemap (CARTO Dark in dark themes, CARTO Light in light themes).
    #[default]
    Auto,
    /// CyclOSM cycling & trail map (bike lanes, singletrack trails, elevation contours).
    Trails,
    /// Pure offline vector route trace with grid (zero network requests).
    Off,
}

impl MapTileStyle {
    pub const ALL: &'static [MapTileStyle] = &[Self::Auto, Self::Trails, Self::Off];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Auto => "Map",
            Self::Trails => "Trails",
            Self::Off => "Off",
        }
    }

    #[must_use]
    pub const fn tooltip(self) -> &'static str {
        match self {
            Self::Auto => "OpenStreetMap basemap automatically adapted to dark/light theme",
            Self::Trails => "CyclOSM cycling & trail map with bike lanes and contours",
            Self::Off => "Offline vector route trace only (no map tile requests)",
        }
    }

    #[must_use]
    pub const fn resolve(self, dark_theme: bool) -> Option<ResolvedTileLayer> {
        match self {
            Self::Auto => Some(if dark_theme {
                ResolvedTileLayer::OsmDark
            } else {
                ResolvedTileLayer::OsmLight
            }),
            Self::Trails => Some(if dark_theme {
                ResolvedTileLayer::CyclOsmDark
            } else {
                ResolvedTileLayer::CyclOsmLight
            }),
            Self::Off => None,
        }
    }
}

/// Concrete remote/cached tile layer after resolving dark/light mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ResolvedTileLayer {
    OsmDark,
    OsmLight,
    CyclOsmDark,
    CyclOsmLight,
}

impl ResolvedTileLayer {
    /// On-disk cache directory slug (dark and light variants share raw cached PNGs).
    #[must_use]
    pub const fn disk_slug(self) -> &'static str {
        match self {
            Self::OsmDark | Self::OsmLight => "osm",
            Self::CyclOsmDark | Self::CyclOsmLight => "cyclosm",
        }
    }

    /// Unique texture cache slug differentiating dark-styled vs light-styled GPU textures.
    #[must_use]
    pub const fn cache_slug(self) -> &'static str {
        match self {
            Self::OsmDark => "osm-dark",
            Self::OsmLight => "osm-light",
            Self::CyclOsmDark => "cyclosm-dark",
            Self::CyclOsmLight => "cyclosm-light",
        }
    }

    #[must_use]
    pub const fn is_dark_styled(self) -> bool {
        matches!(self, Self::OsmDark | Self::CyclOsmDark)
    }

    #[must_use]
    pub const fn attribution(self) -> &'static str {
        match self {
            Self::OsmDark | Self::OsmLight => "© OpenStreetMap contributors",
            Self::CyclOsmDark | Self::CyclOsmLight => "© OpenStreetMap · CyclOSM",
        }
    }

    #[must_use]
    pub fn tile_url(self, coord: TileCoord) -> String {
        match self {
            Self::OsmDark | Self::OsmLight => format!(
                "https://tile.openstreetmap.org/{}/{}/{}.png",
                coord.z, coord.x, coord.y
            ),
            Self::CyclOsmDark | Self::CyclOsmLight => {
                let sub = match (coord.x.wrapping_add(coord.y)) % 3 {
                    0 => 'a',
                    1 => 'b',
                    _ => 'c',
                };
                format!(
                    "https://{sub}.tile-cyclosm.openstreetmap.fr/cyclosm/{}/{}/{}.png",
                    coord.z, coord.x, coord.y
                )
            }
        }
    }
}

/// Slippy-map tile coordinate `(z, x, y)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TileCoord {
    pub z: u8,
    pub x: u32,
    pub y: u32,
}

/// Unique key identifying one cached/rendered tile texture.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TileKey {
    pub layer: ResolvedTileLayer,
    pub coord: TileCoord,
}

/// Decoded RGBA tile bitmap returned from the background tile worker.
#[derive(Clone, Debug)]
pub struct DecodedTile {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

/// Web Mercator viewport fitted to a GPS route bounding box.
#[derive(Clone, Copy, Debug)]
pub struct MapViewport {
    pub zoom: u8,
    pub center_wx: f64,
    pub center_wy: f64,
    pub center_lat: f64,
}

impl MapViewport {
    /// Fits `(min_lat, max_lat, min_lon, max_lon)` into a `width_px x height_px` canvas
    /// with `pad_px` margin on each side.
    #[must_use]
    pub fn fit_bounds(
        bounds: (f64, f64, f64, f64),
        width_px: f32,
        height_px: f32,
        pad_px: f32,
    ) -> Self {
        Self::fit_bounds_with_view(bounds, width_px, height_px, pad_px, 0, None)
    }

    /// Fits `bounds` into the canvas, applying a relative `zoom_offset` and optional geographic
    /// `center_override` `(lat_deg, lon_deg)` for interactive zoom & pan.
    #[must_use]
    pub fn fit_bounds_with_view(
        bounds: (f64, f64, f64, f64),
        width_px: f32,
        height_px: f32,
        pad_px: f32,
        zoom_offset: i8,
        center_override: Option<(f64, f64)>,
    ) -> Self {
        let (min_lat, max_lat, min_lon, max_lon) = bounds;
        let inner_w = f64::from((width_px - pad_px * 2.0).max(32.0));
        let inner_h = f64::from((height_px - pad_px * 2.0).max(32.0));

        let mut base_zoom = MIN_ZOOM;
        for z in (MIN_ZOOM..=MAX_FIT_ZOOM).rev() {
            let (wx0, wy_top) = lat_lon_to_world_px(max_lat, min_lon, z);
            let (wx1, wy_bot) = lat_lon_to_world_px(min_lat, max_lon, z);
            let span_x = (wx1 - wx0).abs();
            let span_y = (wy_bot - wy_top).abs();
            if span_x <= inner_w && span_y <= inner_h {
                base_zoom = z;
                break;
            }
        }

        let chosen_zoom = (i16::from(base_zoom) + i16::from(zoom_offset))
            .clamp(i16::from(MIN_ZOOM), i16::from(MAX_ZOOM)) as u8;

        let (center_wx, center_wy, center_lat) = if let Some((clat, clon)) = center_override {
            let clat = clat.clamp(-MAX_LAT, MAX_LAT);
            let clon = clon.clamp(-180.0, 180.0);
            let (wx, wy) = lat_lon_to_world_px(clat, clon, chosen_zoom);
            (wx, wy, clat)
        } else {
            let (wx0, wy_top) = lat_lon_to_world_px(max_lat, min_lon, chosen_zoom);
            let (wx1, wy_bot) = lat_lon_to_world_px(min_lat, max_lon, chosen_zoom);
            let cwx = (wx0 + wx1) * 0.5;
            let cwy = (wy_top + wy_bot) * 0.5;
            (cwx, cwy, (min_lat + max_lat) * 0.5)
        };

        Self {
            zoom: chosen_zoom,
            center_wx,
            center_wy,
            center_lat,
        }
    }

    /// Converts a screen-space pan delta `(dx, dy)` into the new geographic center `(lat, lon)`.
    #[must_use]
    pub fn panned_center(&self, drag_delta: egui::Vec2) -> (f64, f64) {
        world_px_to_lat_lon(
            self.center_wx - f64::from(drag_delta.x),
            self.center_wy - f64::from(drag_delta.y),
            self.zoom,
        )
    }

    /// Projects a GPS coordinate `(lat_deg, lon_deg)` to screen coordinates inside `rect`.
    #[must_use]
    pub fn project(&self, lat_deg: f64, lon_deg: f64, rect: egui::Rect) -> egui::Pos2 {
        let (wx, wy) = lat_lon_to_world_px(lat_deg, lon_deg, self.zoom);
        let dx = (wx - self.center_wx) as f32;
        let dy = (wy - self.center_wy) as f32;
        egui::pos2(rect.center().x + dx, rect.center().y + dy)
    }

    /// Returns the screen rectangle for a specific tile coordinate at `self.zoom`.
    #[must_use]
    pub fn tile_rect(&self, coord: TileCoord, rect: egui::Rect) -> egui::Rect {
        let tile_wx = f64::from(coord.x) * TILE_SIZE;
        let tile_wy = f64::from(coord.y) * TILE_SIZE;
        let min_x = rect.center().x + (tile_wx - self.center_wx) as f32;
        let min_y = rect.center().y + (tile_wy - self.center_wy) as f32;
        egui::Rect::from_min_size(
            egui::pos2(min_x, min_y),
            egui::vec2(TILE_SIZE as f32, TILE_SIZE as f32),
        )
    }

    /// Returns all slippy-map tiles covering `rect` at `self.zoom` (capped for safety).
    #[must_use]
    pub fn visible_tiles(&self, rect: egui::Rect) -> Vec<TileCoord> {
        let half_w = f64::from(rect.width()) * 0.5;
        let half_h = f64::from(rect.height()) * 0.5;
        let max_tile = (1i64 << self.zoom) - 1;

        let min_tx = ((self.center_wx - half_w) / TILE_SIZE)
            .floor()
            .clamp(0.0, max_tile as f64) as i64;
        let max_tx = ((self.center_wx + half_w) / TILE_SIZE)
            .floor()
            .clamp(0.0, max_tile as f64) as i64;
        let min_ty = ((self.center_wy - half_h) / TILE_SIZE)
            .floor()
            .clamp(0.0, max_tile as f64) as i64;
        let max_ty = ((self.center_wy + half_h) / TILE_SIZE)
            .floor()
            .clamp(0.0, max_tile as f64) as i64;

        let mut coords = Vec::new();
        for ty in min_ty..=max_ty {
            for tx in min_tx..=max_tx {
                if coords.len() >= MAX_TILES_PER_VIEW {
                    return coords;
                }
                coords.push(TileCoord {
                    z: self.zoom,
                    x: tx as u32,
                    y: ty as u32,
                });
            }
        }
        coords
    }

    /// Approximate ground meters represented by 1 logical pixel at `self.center_lat`.
    #[must_use]
    pub fn meters_per_pixel(&self) -> f64 {
        const EQUATOR_METERS_PER_PX_Z0: f64 = 156_543.033_928_040_97;
        let lat_rad = self.center_lat.clamp(-MAX_LAT, MAX_LAT).to_radians();
        EQUATOR_METERS_PER_PX_Z0 * lat_rad.cos() / f64::from(1u32 << self.zoom)
    }

    /// Computes a clean rounded scale bar `(bar_width_px, label)` fitting within `max_bar_px`.
    #[must_use]
    pub fn scale_bar(&self, imperial: bool, max_bar_px: f32) -> (f32, String) {
        let mpp = self.meters_per_pixel().max(0.01);
        let max_m = mpp * f64::from(max_bar_px.max(24.0));
        if imperial {
            const STEPS: &[(f64, &str)] = &[
                (30.48, "100 ft"),
                (60.96, "200 ft"),
                (152.4, "500 ft"),
                (402.336, "0.25 mi"),
                (804.672, "0.5 mi"),
                (1_609.344, "1 mi"),
                (3_218.688, "2 mi"),
                (8_046.72, "5 mi"),
                (16_093.44, "10 mi"),
                (32_186.88, "20 mi"),
                (80_467.2, "50 mi"),
                (160_934.4, "100 mi"),
            ];
            let (meters, label) = STEPS
                .iter()
                .rev()
                .find(|(m, _)| *m <= max_m)
                .copied()
                .unwrap_or(STEPS[0]);
            ((meters / mpp) as f32, label.to_owned())
        } else {
            const STEPS: &[(f64, &str)] = &[
                (50.0, "50 m"),
                (100.0, "100 m"),
                (200.0, "200 m"),
                (500.0, "500 m"),
                (1_000.0, "1 km"),
                (2_000.0, "2 km"),
                (5_000.0, "5 km"),
                (10_000.0, "10 km"),
                (20_000.0, "20 km"),
                (50_000.0, "50 km"),
                (100_000.0, "100 km"),
            ];
            let (meters, label) = STEPS
                .iter()
                .rev()
                .find(|(m, _)| *m <= max_m)
                .copied()
                .unwrap_or(STEPS[0]);
            ((meters / mpp) as f32, label.to_owned())
        }
    }
}

/// Converts `(lat_deg, lon_deg)` to global Web Mercator pixel coordinates at `zoom`.
#[must_use]
pub fn lat_lon_to_world_px(lat_deg: f64, lon_deg: f64, zoom: u8) -> (f64, f64) {
    let lat = lat_deg.clamp(-MAX_LAT, MAX_LAT).to_radians();
    let world_size = TILE_SIZE * f64::from(1u32 << zoom);
    let x = ((lon_deg + 180.0) / 360.0) * world_size;
    let sin_lat = lat.sin();
    let y = (0.5 - ((1.0 + sin_lat) / (1.0 - sin_lat)).ln() / (4.0 * std::f64::consts::PI))
        * world_size;
    (x, y)
}

/// Inverse of [`lat_lon_to_world_px`]: converts global Web Mercator pixel coordinates back to
/// `(lat_deg, lon_deg)` at `zoom`.
#[must_use]
pub fn world_px_to_lat_lon(wx: f64, wy: f64, zoom: u8) -> (f64, f64) {
    let world_size = TILE_SIZE * f64::from(1u32 << zoom);
    let lon = (wx.clamp(0.0, world_size) / world_size) * 360.0 - 180.0;
    let n = std::f64::consts::PI * (1.0 - 2.0 * (wy.clamp(0.0, world_size) / world_size));
    let lat = n.sinh().atan().to_degrees().clamp(-MAX_LAT, MAX_LAT);
    (lat, lon)
}

/// Disk cache path for a tile under `cache_root/map_tiles/<layer>/<z>/<x>/<y>.png`.
#[must_use]
pub fn tile_cache_path(cache_root: &Path, key: TileKey) -> PathBuf {
    cache_root
        .join("map_tiles")
        .join(key.layer.disk_slug())
        .join(key.coord.z.to_string())
        .join(key.coord.x.to_string())
        .join(format!("{}.png", key.coord.y))
}

/// Loads a tile from the local disk cache if fresh, otherwise fetches it over HTTPS
/// via `curl`, validates & caches it atomically, and decodes it to RGBA.
pub fn fetch_or_load_tile(cache_root: &Path, key: TileKey) -> Result<DecodedTile, String> {
    let path = tile_cache_path(cache_root, key);
    let dark = key.layer.is_dark_styled();
    let cached_fresh = fs::metadata(&path)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|ts| SystemTime::now().duration_since(ts).ok())
        .is_some_and(|age| age < TILE_CACHE_TTL);

    if cached_fresh
        && let Ok(bytes) = fs::read(&path)
        && let Ok(decoded) = decode_tile_png(&bytes, dark)
    {
        return Ok(decoded);
    }

    let url = key.layer.tile_url(key.coord);
    match fetch_tile_bytes(&url) {
        Ok(bytes) => {
            let decoded = decode_tile_png(&bytes, dark)?;
            write_tile_cache(&path, &bytes);
            Ok(decoded)
        }
        Err(fetch_err) => {
            // Offline fallback: reuse stale cached tile if present on disk.
            if let Ok(bytes) = fs::read(&path)
                && let Ok(decoded) = decode_tile_png(&bytes, dark)
            {
                return Ok(decoded);
            }
            Err(fetch_err)
        }
    }
}

fn fetch_tile_bytes(url: &str) -> Result<Vec<u8>, String> {
    let out = Command::new("curl")
        .args([
            "--silent",
            "--show-error",
            "--fail",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--location",
            "--max-redirs",
            "2",
            "--max-time",
            "8",
            "--user-agent",
            USER_AGENT,
            url,
        ])
        .output()
        .map_err(|e| format!("Failed to invoke curl for map tile: {e}"))?;

    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!("Tile request failed: {}", stderr.trim()));
    }
    if out.stdout.len() < 16 || out.stdout.len() > 2 * 1024 * 1024 {
        return Err("Map tile response size out of expected bounds.".to_owned());
    }
    Ok(out.stdout)
}

fn decode_tile_png(bytes: &[u8], dark_style: bool) -> Result<DecodedTile, String> {
    let img = image::load_from_memory(bytes)
        .map_err(|e| format!("Failed to decode map tile image: {e}"))?;
    if img.width() == 0
        || img.height() == 0
        || img.width() > MAX_TILE_DIMENSION
        || img.height() > MAX_TILE_DIMENSION
    {
        return Err("Map tile dimensions out of bounds.".to_owned());
    }
    let width = img.width() as usize;
    let height = img.height() as usize;
    let mut rgba = img.to_rgba8().into_raw();
    if dark_style {
        apply_dark_map_filter(&mut rgba);
    }
    Ok(DecodedTile {
        width,
        height,
        rgba,
    })
}

/// Converts a daylight OpenStreetMap/CyclOSM RGBA tile into a dark-theme basemap
/// (equivalent to CSS `invert(100%) hue-rotate(180deg)` with cool slate tone-mapping):
/// light beige land becomes dark charcoal, water stays deep blue, parks stay muted green,
/// and dark map labels become crisp light text so colored GPS traces pop cleanly.
fn apply_dark_map_filter(rgba: &mut [u8]) {
    for px in rgba.as_chunks_mut::<4>().0 {
        let [r, g, b] = [i32::from(px[0]), i32::from(px[1]), i32::from(px[2])];
        let mn = r.min(g).min(b);
        let mx = r.max(g).max(b);
        // Luminance-inverting 180-degree hue-preserving transform:
        // c' = 255 - (min + max) + c
        let base = 255 - mn - mx;
        let dr = (base + r).clamp(0, 255) as f32;
        let dg = (base + g).clamp(0, 255) as f32;
        let db = (base + b).clamp(0, 255) as f32;

        // Subtle cool slate lift & soft contrast compression to match dark themes.
        px[0] = (dr * 0.78 + 18.0).round().clamp(0.0, 255.0) as u8;
        px[1] = (dg * 0.80 + 20.0).round().clamp(0.0, 255.0) as u8;
        px[2] = (db * 0.86 + 26.0).round().clamp(0.0, 255.0) as u8;
    }
}

fn write_tile_cache(path: &Path, bytes: &[u8]) {
    let Some(parent) = path.parent() else {
        return;
    };
    if fs::create_dir_all(parent).is_err() {
        return;
    }
    let seq = TILE_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp = parent.join(format!(".tile.{}.{}.tmp", std::process::id(), seq));
    if fs::write(&tmp, bytes).is_err() {
        let _ = fs::remove_file(&tmp);
        return;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    }
    if fs::rename(&tmp, path).is_err() {
        let _ = fs::remove_file(&tmp);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_mercator_projects_and_fits_boulder_loop() {
        // Boulder, CO ~10 km loop
        let bounds = (39.98, 40.06, -105.32, -105.22);
        let vp = MapViewport::fit_bounds(bounds, 460.0, 180.0, 16.0);
        assert!((10..=14).contains(&vp.zoom), "zoom={}", vp.zoom);

        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(460.0, 180.0));
        let p_sw = vp.project(bounds.0, bounds.2, rect);
        let p_ne = vp.project(bounds.1, bounds.3, rect);
        assert!(p_sw.x >= 10.0 && p_ne.x <= 450.0);
        assert!(p_ne.y >= 10.0 && p_sw.y <= 170.0);
        assert!(p_ne.y < p_sw.y, "north must be above south");

        let tiles = vp.visible_tiles(rect);
        assert!(
            !tiles.is_empty() && tiles.len() <= 9,
            "tiles={}",
            tiles.len()
        );

        let (bar_px, label) = vp.scale_bar(false, 90.0);
        assert!(bar_px > 10.0 && bar_px <= 95.0);
        assert!(label.ends_with("km") || label.ends_with('m'));
    }

    #[test]
    fn resolves_dark_light_and_trail_layers_with_keyless_urls() {
        assert_eq!(
            MapTileStyle::Auto.resolve(true),
            Some(ResolvedTileLayer::OsmDark)
        );
        assert_eq!(
            MapTileStyle::Auto.resolve(false),
            Some(ResolvedTileLayer::OsmLight)
        );
        assert_eq!(
            MapTileStyle::Trails.resolve(true),
            Some(ResolvedTileLayer::CyclOsmDark)
        );
        assert_eq!(
            MapTileStyle::Trails.resolve(false),
            Some(ResolvedTileLayer::CyclOsmLight)
        );
        assert_eq!(MapTileStyle::Off.resolve(true), None);

        let coord = TileCoord {
            z: 12,
            x: 849,
            y: 1551,
        };
        assert_eq!(
            ResolvedTileLayer::OsmDark.tile_url(coord),
            "https://tile.openstreetmap.org/12/849/1551.png"
        );
        assert!(
            ResolvedTileLayer::CyclOsmDark
                .tile_url(coord)
                .contains("/cyclosm/12/849/1551.png")
        );
    }

    #[test]
    fn dark_map_filter_darkens_land_preserves_water_blue_and_lightens_labels() {
        // [beige land, blue water, green park, dark label]
        let mut pixels = vec![
            242, 239, 233, 255, // land
            170, 211, 223, 255, // water
            200, 235, 190, 255, // park
            30, 30, 30, 255, // label text
        ];
        apply_dark_map_filter(&mut pixels);

        // Land became dark charcoal
        assert!(pixels[0] < 50 && pixels[1] < 50 && pixels[2] < 55);
        // Water stayed bluish (B > G > R)
        assert!(pixels[6] > pixels[5] && pixels[5] > pixels[4]);
        // Park stayed greenish (G > R)
        assert!(pixels[9] > pixels[8]);
        // Dark label became bright readable text
        assert!(pixels[12] > 180 && pixels[13] > 180 && pixels[14] > 180);
    }
}
