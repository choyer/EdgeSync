//! Activity Analysis tab inside the Edit Activity Details right-hand `Sheet`:
//! Web Mercator OSM/CARTO/CyclOSM tiled GPS route map, interactive Elevation/Speed/HR/
//! Cadence/Power chart with synced crosshair, extra sensor summary cards, and Laps disclosure.

use egui::epaint::{Mesh, Vertex};
use fastframe_ui::{Disclosure, Label, Progress, Size, Skeleton, TextRole, tokens};

use crate::app::{EdgeSyncApp, RouteColorMode, TelemetryStream, telemetry_has_stream};
use crate::fit::{self, ActivityTelemetry, TrackPoint};
use crate::map_tiles::{MAX_ZOOM, MapTileStyle, MapViewport, TileKey};
use crate::ui::rides::{paint_grid_card, paint_metric_tile};

#[derive(Clone, Copy, Debug, Default)]
struct MapViewState {
    zoom_offset: i8,
    center_override: Option<(f64, f64)>,
    wheel_accum: f32,
}

const CHART_ROSE: egui::Color32 = egui::Color32::from_rgb(0xf7, 0x76, 0x8e);
const CHART_CYAN: egui::Color32 = egui::Color32::from_rgb(0x7d, 0xcf, 0xff);
const CHART_GREEN: egui::Color32 = egui::Color32::from_rgb(0x73, 0xda, 0xca);
const CHART_AMBER: egui::Color32 = egui::Color32::from_rgb(0xe0, 0xaf, 0x68);
const CHART_VIOLET: egui::Color32 = egui::Color32::from_rgb(0xbb, 0x9a, 0xf7);

/// Renders the `Analysis` tab body inside the Edit Activity Details sheet.
pub fn show(app: &mut EdgeSyncApp, ui: &mut egui::Ui, sha: &str, field_w: f32) {
    app.ensure_inspected_telemetry(sha);

    let theme = tokens(ui.ctx());
    let colors = &theme.colors;
    let muted = colors.muted_foreground;
    let card_fill = colors.secondary.background.gamma_multiply(0.45);
    let card_stroke = egui::Stroke::new(1.0, colors.border);

    if app.inspected_telemetry_loading {
        ui.horizontal(|ui| {
            ui.add(Progress::new().small());
            ui.add_space(6.0);
            ui.add(
                Label::new("Parsing FIT route & telemetry…")
                    .font(TextRole::Caption)
                    .color(muted),
            );
        });
        ui.add_space(6.0);
        ui.add(
            Skeleton::new()
                .size(egui::vec2(field_w, 178.0))
                .rounded(8.0),
        );
        ui.add_space(8.0);
        ui.add(
            Skeleton::new()
                .size(egui::vec2(field_w, 152.0))
                .rounded(8.0),
        );
        ui.add_space(8.0);
        ui.add(Skeleton::new().size(egui::vec2(field_w, 40.0)).rounded(6.0));
        return;
    }

    if let Some(err) = app.inspected_telemetry_error.as_deref() {
        paint_grid_card(ui, field_w, 56.0, card_fill, card_stroke, |ui| {
            ui.add(
                Label::new("Could not parse detailed FIT telemetry")
                    .font(TextRole::Body)
                    .color(colors.foreground),
            );
            ui.add(Label::new(err).font(TextRole::Caption).color(muted));
        });
        return;
    }

    let Some(telemetry) = app.inspected_telemetry.clone() else {
        return;
    };

    let imperial = app.settings.imperial_units;
    let hover_id = ui.make_persistent_id(("analysis-hover-idx", sha));
    let mut hover_idx: Option<usize> = ui.data(|d| d.get_temp(hover_id)).flatten();
    if let Some(i) = hover_idx
        && i >= telemetry.points.len()
    {
        hover_idx = None;
    }
    let mut next_hover_idx: Option<usize> = None;

    // 1. GPS Route Trace + OpenStreetMap / CyclOSM Basemap Card
    if telemetry.has_gps() {
        if let Some(route_hover) = paint_route_card(
            app, ui, sha, &telemetry, field_w, imperial, theme.dark, hover_idx,
        ) {
            next_hover_idx = Some(route_hover);
        }
        ui.add_space(8.0);
    }

    // 2. Interactive Telemetry Chart (Elevation / Speed / HR / Cadence / Power)
    let available_streams: Vec<TelemetryStream> = TelemetryStream::ALL
        .iter()
        .copied()
        .filter(|&s| telemetry_has_stream(&telemetry, s))
        .collect();
    if !available_streams.is_empty() {
        if !available_streams.contains(&app.telemetry_stream) {
            app.telemetry_stream = available_streams[0];
        }
        if let Some(chart_hover) = paint_telemetry_card(
            app,
            ui,
            &telemetry,
            &available_streams,
            field_w,
            imperial,
            next_hover_idx.or(hover_idx),
        ) {
            next_hover_idx = Some(chart_hover);
        }
        ui.add_space(8.0);
    } else if !telemetry.has_gps() {
        paint_grid_card(ui, field_w, 56.0, card_fill, card_stroke, |ui| {
            ui.add(
                Label::new("No GPS or time-series telemetry records found in this FIT file.")
                    .font(TextRole::Caption)
                    .color(muted),
            );
        });
        ui.add_space(8.0);
    }

    ui.data_mut(|d| d.insert_temp(hover_id, next_hover_idx));

    // 3. Extra Sensor Summary Row (only when sensor data exists)
    if telemetry.sensors.has_any() {
        paint_sensor_row(ui, &telemetry, field_w);
        ui.add_space(8.0);
    }

    // 4. Laps Disclosure (shown when activity has > 1 lap)
    if telemetry.laps.len() > 1 {
        paint_laps_disclosure(ui, sha, &telemetry, field_w, imperial);
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_route_card(
    app: &mut EdgeSyncApp,
    ui: &mut egui::Ui,
    sha: &str,
    telemetry: &ActivityTelemetry,
    field_w: f32,
    imperial: bool,
    dark_theme: bool,
    hover_idx: Option<usize>,
) -> Option<usize> {
    let theme = tokens(ui.ctx());
    let colors = &theme.colors;
    let muted = colors.muted_foreground;
    let card_fill = colors.secondary.background.gamma_multiply(0.45);
    let card_stroke = egui::Stroke::new(1.0, colors.border);
    let bounds = telemetry.gps_bounds?;

    let mut hovered_point: Option<usize> = None;

    egui::Frame::NONE
        .fill(card_fill)
        .stroke(card_stroke)
        .corner_radius(egui::CornerRadius::same(8))
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width((field_w - 20.0).max(160.0));

            // Header bar: GPS Route + Map style pills (left) | Color-by pills (right)
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                ui.add(egui::Label::new(
                    egui::RichText::new("GPS Route")
                        .font(egui::FontId::new(
                            11.5,
                            egui::FontFamily::Name("inter-semibold".into()),
                        ))
                        .color(colors.foreground),
                ));
                ui.add_space(4.0);
                for &style in MapTileStyle::ALL {
                    let selected = app.map_tile_style == style;
                    if paint_mini_pill(
                        ui,
                        style.label(),
                        selected,
                        colors.primary.background,
                        colors.primary.foreground,
                        colors.secondary.background,
                        colors.border,
                        muted,
                    )
                    .on_hover_text(style.tooltip())
                    .clicked()
                    {
                        app.map_tile_style = style;
                    }
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 3.0;
                    let modes: Vec<RouteColorMode> = RouteColorMode::ALL
                        .iter()
                        .copied()
                        .filter(|&m| match m {
                            RouteColorMode::Solid => true,
                            RouteColorMode::Elevation => telemetry.has_elevation,
                            RouteColorMode::Speed => telemetry.has_speed,
                            RouteColorMode::HeartRate => telemetry.has_hr,
                        })
                        .collect();
                    if !modes.contains(&app.route_color_mode) {
                        app.route_color_mode = RouteColorMode::Solid;
                    }
                    for &mode in modes.iter().rev() {
                        let selected = app.route_color_mode == mode;
                        if paint_mini_pill(
                            ui,
                            mode.label(),
                            selected,
                            colors.primary.background,
                            colors.primary.foreground,
                            colors.secondary.background,
                            colors.border,
                            muted,
                        )
                        .on_hover_text(format!("Color GPS route by {}", mode.label()))
                        .clicked()
                        {
                            app.route_color_mode = mode;
                        }
                    }
                });
            });

            ui.add_space(6.0);

            // Map canvas (click+drag to pan, double-click or Ctrl+scroll or +/- buttons to zoom)
            let map_w = ui.available_width();
            let map_h = 152.0;
            let (rect, resp) =
                ui.allocate_exact_size(egui::vec2(map_w, map_h), egui::Sense::click_and_drag());

            let view_id = ui.make_persistent_id(("analysis-map-view", sha));
            let mut view: MapViewState = ui.data(|d| d.get_temp(view_id)).unwrap_or_default();

            let base_vp = MapViewport::fit_bounds(bounds, rect.width(), rect.height(), 16.0);
            let min_offset = 2i16 - i16::from(base_vp.zoom);
            let max_offset = i16::from(MAX_ZOOM) - i16::from(base_vp.zoom);

            let mut viewport = MapViewport::fit_bounds_with_view(
                bounds,
                rect.width(),
                rect.height(),
                16.0,
                view.zoom_offset,
                view.center_override,
            );

            // Top-right floating zoom controls (+, -, and Fit when zoomed/panned)
            let is_modified = view.zoom_offset != 0 || view.center_override.is_some();
            let btn_sz = 20.0;
            let btn_gap = 3.0;
            let btn_x = rect.right() - btn_sz - 6.0;
            let plus_rect = egui::Rect::from_min_size(
                egui::pos2(btn_x, rect.top() + 6.0),
                egui::vec2(btn_sz, btn_sz),
            );
            let minus_rect = egui::Rect::from_min_size(
                egui::pos2(btn_x, plus_rect.bottom() + btn_gap),
                egui::vec2(btn_sz, btn_sz),
            );
            let fit_rect = egui::Rect::from_min_size(
                egui::pos2(btn_x, minus_rect.bottom() + btn_gap),
                egui::vec2(btn_sz, btn_sz),
            );

            let plus_resp = ui
                .interact(plus_rect, view_id.with("zoom-in"), egui::Sense::click())
                .on_hover_text("Zoom in (mouse wheel or double-click)");
            let minus_resp = ui
                .interact(minus_rect, view_id.with("zoom-out"), egui::Sense::click())
                .on_hover_text("Zoom out (mouse wheel)");
            let fit_resp = is_modified.then(|| {
                ui.interact(fit_rect, view_id.with("zoom-fit"), egui::Sense::click())
                    .on_hover_text("Reset map zoom & center to full route")
            });

            let over_controls = plus_resp.hovered()
                || minus_resp.hovered()
                || fit_resp.as_ref().is_some_and(egui::Response::hovered);

            let mut zoom_delta: i16 = 0;
            if plus_resp.clicked() {
                zoom_delta += 1;
            }
            if minus_resp.clicked() {
                zoom_delta -= 1;
            }
            if fit_resp.as_ref().is_some_and(egui::Response::clicked) {
                view = MapViewState::default();
            } else {
                if !over_controls && resp.double_clicked() {
                    zoom_delta += 1;
                }
                if resp.hovered() {
                    let (z_factor, wheel_y) = ui.ctx().input_mut(|i| {
                        let zf = i.zoom_delta();
                        let wy = i.smooth_scroll_delta.y;
                        if wy.abs() > 0.01 {
                            // Consume wheel scroll over the map so the outer Sheet doesn't scroll
                            // while zooming the map.
                            i.smooth_scroll_delta.y = 0.0;
                            i.events
                                .retain(|ev| !matches!(ev, egui::Event::MouseWheel { .. }));
                        }
                        (zf, wy)
                    });
                    if z_factor > 1.04 {
                        zoom_delta += 1;
                    } else if z_factor < 0.96 {
                        zoom_delta -= 1;
                    } else if wheel_y.abs() > 0.01 {
                        // Accumulate smooth/trackpad wheel deltas so each discrete notch zooms 1 step.
                        view.wheel_accum += wheel_y;
                        const NOTCH_PX: f32 = 24.0;
                        if view.wheel_accum >= NOTCH_PX {
                            zoom_delta += 1;
                            view.wheel_accum = 0.0;
                        } else if view.wheel_accum <= -NOTCH_PX {
                            zoom_delta -= 1;
                            view.wheel_accum = 0.0;
                        }
                    }
                } else {
                    view.wheel_accum = 0.0;
                }
                if zoom_delta != 0 {
                    let next_off = (i16::from(view.zoom_offset) + zoom_delta)
                        .clamp(min_offset, max_offset) as i8;
                    view.zoom_offset = next_off;
                    if view.zoom_offset <= 0 {
                        view.center_override = None;
                    }
                }
                if !over_controls && resp.dragged() {
                    let delta = resp.drag_delta();
                    if delta != egui::Vec2::ZERO {
                        view.center_override = Some(viewport.panned_center(delta));
                    }
                }
            }

            ui.data_mut(|d| d.insert_temp(view_id, view));
            viewport = MapViewport::fit_bounds_with_view(
                bounds,
                rect.width(),
                rect.height(),
                16.0,
                view.zoom_offset,
                view.center_override,
            );

            if !over_controls {
                if resp.dragged() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                } else if resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
                }
            }

            let map_bg = if dark_theme {
                egui::Color32::from_rgb(0x13, 0x15, 0x1f)
            } else {
                egui::Color32::from_rgb(0xeb, 0xee, 0xf4)
            };
            let painter = ui.painter_at(rect);
            painter.rect_filled(rect, egui::CornerRadius::same(6), map_bg);

            let resolved_layer = app.map_tile_style.resolve(dark_theme);
            let mut any_tile_drawn = false;

            if let Some(layer) = resolved_layer {
                let coords = viewport.visible_tiles(rect);
                let keys: Vec<TileKey> = coords
                    .iter()
                    .copied()
                    .map(|coord| TileKey { layer, coord })
                    .collect();
                app.request_map_tiles(&keys);

                for key in keys {
                    if let Some(tex_id) = app.map_tile_texture(ui.ctx(), key) {
                        let trect = viewport.tile_rect(key.coord, rect);
                        painter.image(
                            tex_id,
                            trect,
                            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                            egui::Color32::WHITE,
                        );
                        any_tile_drawn = true;
                    }
                }
            }

            // Fallback grid when map tiles are off or still loading/offline.
            if !any_tile_drawn {
                let grid_stroke = egui::Stroke::new(1.0, colors.border.gamma_multiply(0.45));
                for frac in [0.25_f32, 0.5, 0.75] {
                    let y = rect.top() + rect.height() * frac;
                    painter.hline(rect.x_range(), y, grid_stroke);
                    let x = rect.left() + rect.width() * frac;
                    painter.vline(x, rect.y_range(), grid_stroke);
                }
            }

            // Project GPS points
            let projected: Vec<(usize, egui::Pos2, &TrackPoint)> = telemetry
                .points
                .iter()
                .enumerate()
                .filter_map(|(idx, pt)| {
                    let (lat, lon) = (pt.lat_deg?, pt.lon_deg?);
                    Some((idx, viewport.project(lat, lon, rect), pt))
                })
                .collect();

            // Nearest-point hover picking on route trace
            if !over_controls
                && !resp.dragged()
                && let Some(pointer) = resp.hover_pos()
            {
                let mut best: Option<(usize, f32)> = None;
                for &(idx, pos, _) in &projected {
                    let d2 = pos.distance_sq(pointer);
                    if d2 <= 18.0 * 18.0 && best.is_none_or(|(_, bd2)| d2 < bd2) {
                        best = Some((idx, d2));
                    }
                }
                hovered_point = best.map(|(idx, _)| idx);
            }

            // Draw route dark halo + colored segments
            if projected.len() >= 2 {
                let raw_pts: Vec<egui::Pos2> = projected.iter().map(|(_, p, _)| *p).collect();
                painter.add(egui::Shape::line(
                    raw_pts,
                    egui::Stroke::new(5.2, egui::Color32::from_black_alpha(120)),
                ));

                let color_range = route_metric_range(&projected, app.route_color_mode);
                for win in projected.windows(2) {
                    let (_, p0, pt0) = win[0];
                    let (_, p1, _) = win[1];
                    let seg_color = match (app.route_color_mode, color_range) {
                        (RouteColorMode::Solid, _) | (_, None) => colors.primary.background,
                        (mode, Some((lo, hi))) => {
                            let val = route_point_value(pt0, mode).unwrap_or(lo);
                            let t = if (hi - lo).abs() > 1e-6 {
                                ((val - lo) / (hi - lo)).clamp(0.0, 1.0) as f32
                            } else {
                                0.5
                            };
                            gradient_color(t, mode)
                        }
                    };
                    painter.line_segment([p0, p1], egui::Stroke::new(2.7, seg_color));
                }

                // Start marker (green) & Finish marker (rose)
                let start_pos = projected[0].1;
                let end_pos = projected[projected.len() - 1].1;
                painter.circle_filled(end_pos, 4.8, CHART_ROSE);
                painter.circle_stroke(end_pos, 4.8, egui::Stroke::new(1.5, map_bg));

                painter.circle_filled(start_pos, 5.2, map_bg);
                painter.circle_stroke(start_pos, 5.2, egui::Stroke::new(2.0, CHART_GREEN));
                painter.circle_filled(start_pos, 2.2, CHART_GREEN);
            }

            // Synced hover marker (from either chart or route hover)
            let active_hover = hovered_point.or(hover_idx);
            if let Some(hidx) = active_hover
                && let Some(pt) = telemetry.points.get(hidx)
                && let (Some(lat), Some(lon)) = (pt.lat_deg, pt.lon_deg)
            {
                let pos = viewport.project(lat, lon, rect);
                painter.circle_filled(pos, 8.5, CHART_ROSE.gamma_multiply(0.28));
                painter.circle_filled(pos, 4.2, egui::Color32::WHITE);
                painter.circle_stroke(pos, 4.2, egui::Stroke::new(2.0, CHART_ROSE));
            }

            // Bottom-left attribution badge (required by OSM / CARTO / CyclOSM)
            if let Some(layer) = resolved_layer {
                let attr_galley = painter.layout_no_wrap(
                    layer.attribution().to_owned(),
                    egui::FontId::proportional(9.5),
                    egui::Color32::from_gray(if dark_theme { 205 } else { 55 }),
                );
                let attr_rect = egui::Rect::from_min_size(
                    egui::pos2(
                        rect.left() + 6.0,
                        rect.bottom() - attr_galley.size().y - 9.0,
                    ),
                    egui::vec2(attr_galley.size().x + 8.0, attr_galley.size().y + 4.0),
                );
                painter.rect_filled(
                    attr_rect,
                    egui::CornerRadius::same(3),
                    if dark_theme {
                        egui::Color32::from_black_alpha(145)
                    } else {
                        egui::Color32::from_white_alpha(195)
                    },
                );
                painter.galley(
                    egui::pos2(attr_rect.left() + 4.0, attr_rect.top() + 2.0),
                    attr_galley,
                    egui::Color32::PLACEHOLDER,
                );
            }

            // Bottom-right scale bar
            let (bar_px, scale_label) = viewport.scale_bar(imperial, 84.0);
            let scale_galley = painter.layout_no_wrap(
                scale_label,
                egui::FontId::proportional(9.5),
                egui::Color32::from_gray(if dark_theme { 215 } else { 40 }),
            );
            let pill_w = bar_px.max(scale_galley.size().x) + 12.0;
            let pill_h = scale_galley.size().y + 11.0;
            let scale_rect = egui::Rect::from_min_size(
                egui::pos2(rect.right() - pill_w - 6.0, rect.bottom() - pill_h - 6.0),
                egui::vec2(pill_w, pill_h),
            );
            painter.rect_filled(
                scale_rect,
                egui::CornerRadius::same(4),
                if dark_theme {
                    egui::Color32::from_black_alpha(150)
                } else {
                    egui::Color32::from_white_alpha(200)
                },
            );
            painter.galley(
                egui::pos2(
                    scale_rect.center().x - scale_galley.size().x * 0.5,
                    scale_rect.top() + 2.0,
                ),
                scale_galley,
                egui::Color32::PLACEHOLDER,
            );
            let bar_y = scale_rect.bottom() - 4.5;
            let bx0 = scale_rect.center().x - bar_px * 0.5;
            let bx1 = scale_rect.center().x + bar_px * 0.5;
            let bar_stroke = egui::Stroke::new(
                1.3,
                egui::Color32::from_gray(if dark_theme { 210 } else { 55 }),
            );
            painter.line_segment([egui::pos2(bx0, bar_y), egui::pos2(bx1, bar_y)], bar_stroke);
            painter.line_segment(
                [egui::pos2(bx0, bar_y - 2.5), egui::pos2(bx0, bar_y + 2.5)],
                bar_stroke,
            );
            painter.line_segment(
                [egui::pos2(bx1, bar_y - 2.5), egui::pos2(bx1, bar_y + 2.5)],
                bar_stroke,
            );

            // Paint floating top-right map zoom controls (+, −, Fit)
            let paint_map_btn = |r: egui::Rect, glyph: &str, hovered: bool, enabled: bool| {
                let bg = if hovered && enabled {
                    colors.secondary.background
                } else if dark_theme {
                    egui::Color32::from_rgba_unmultiplied(22, 24, 34, 210)
                } else {
                    egui::Color32::from_rgba_unmultiplied(245, 247, 252, 225)
                };
                let fg = if !enabled {
                    muted.gamma_multiply(0.45)
                } else if hovered {
                    colors.foreground
                } else {
                    colors.foreground.gamma_multiply(0.85)
                };
                painter.rect_filled(r, egui::CornerRadius::same(4), bg);
                painter.rect_stroke(
                    r,
                    egui::CornerRadius::same(4),
                    egui::Stroke::new(1.0, colors.border),
                    egui::StrokeKind::Inside,
                );
                let g = painter.layout_no_wrap(
                    glyph.to_owned(),
                    egui::FontId::new(12.5, egui::FontFamily::Name("inter-semibold".into())),
                    fg,
                );
                painter.galley(
                    egui::pos2(
                        (r.center().x - g.size().x * 0.5).round(),
                        (r.center().y - g.size().y * 0.5).round(),
                    ),
                    g,
                    egui::Color32::PLACEHOLDER,
                );
            };
            let can_zoom_in = viewport.zoom < MAX_ZOOM;
            let can_zoom_out = viewport.zoom > 2;
            paint_map_btn(plus_rect, "+", plus_resp.hovered(), can_zoom_in);
            paint_map_btn(minus_rect, "−", minus_resp.hovered(), can_zoom_out);
            if let Some(fr) = &fit_resp {
                paint_map_btn(fit_rect, "⟲", fr.hovered(), true);
            }

            // Outer border around map canvas
            painter.rect_stroke(
                rect,
                egui::CornerRadius::same(6),
                egui::Stroke::new(1.0, colors.border),
                egui::StrokeKind::Inside,
            );
        });

    hovered_point
}

fn paint_telemetry_card(
    app: &mut EdgeSyncApp,
    ui: &mut egui::Ui,
    telemetry: &ActivityTelemetry,
    available_streams: &[TelemetryStream],
    field_w: f32,
    imperial: bool,
    hover_idx: Option<usize>,
) -> Option<usize> {
    let theme = tokens(ui.ctx());
    let colors = &theme.colors;
    let muted = colors.muted_foreground;
    let card_fill = colors.secondary.background.gamma_multiply(0.45);
    let card_stroke = egui::Stroke::new(1.0, colors.border);

    let active = app.telemetry_stream;
    let accent = stream_color(active, colors.primary.background);

    // Extract active series `(point_idx, x_val, y_display_val)`
    let use_distance_x = telemetry
        .points
        .iter()
        .filter_map(|p| p.distance_m)
        .fold(0.0_f64, f64::max)
        > 10.0;
    let x_max = if use_distance_x {
        telemetry
            .points
            .iter()
            .filter_map(|p| p.distance_m)
            .fold(0.0_f64, f64::max)
            .max(1.0)
    } else {
        telemetry
            .points
            .last()
            .map(|p| p.elapsed_secs)
            .unwrap_or(1.0)
            .max(1.0)
    };

    let samples: Vec<(usize, f64, f64)> = telemetry
        .points
        .iter()
        .enumerate()
        .filter_map(|(idx, pt)| {
            let y = stream_display_value(pt, active, imperial)?;
            let x = if use_distance_x {
                pt.distance_m.unwrap_or(0.0)
            } else {
                pt.elapsed_secs
            };
            Some((idx, x, y))
        })
        .collect();

    if samples.len() < 2 {
        return None;
    }

    let (raw_min, raw_max, avg_val) = {
        let mut lo = f64::INFINITY;
        let mut hi = f64::NEG_INFINITY;
        let mut sum = 0.0;
        for &(_, _, y) in &samples {
            lo = lo.min(y);
            hi = hi.max(y);
            sum += y;
        }
        (lo, hi, sum / samples.len() as f64)
    };
    let span = (raw_max - raw_min).max(1.0);
    let y_min = if active == TelemetryStream::Elevation {
        raw_min - span * 0.08
    } else {
        (raw_min - span * 0.08).max(0.0)
    };
    let y_max = raw_max + span * 0.10;

    let mut chart_hover: Option<usize> = None;

    egui::Frame::NONE
        .fill(card_fill)
        .stroke(card_stroke)
        .corner_radius(egui::CornerRadius::same(8))
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width((field_w - 20.0).max(160.0));

            // Header bar: Stream pills (left) | Avg / Max summary (right)
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                for &stream in available_streams {
                    let selected = app.telemetry_stream == stream;
                    let s_color = stream_color(stream, colors.primary.background);
                    let active_bg = s_color.gamma_multiply(0.22);
                    let active_fg = s_color;
                    let resp = paint_tinted_pill(
                        ui,
                        stream.label(),
                        selected,
                        active_bg,
                        active_fg,
                        s_color.gamma_multiply(0.55),
                        colors.secondary.background,
                        colors.border,
                        muted,
                    );
                    if resp.clicked() {
                        app.telemetry_stream = stream;
                    }
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let unit = stream_unit(active, imperial);
                    let summary = if active == TelemetryStream::Elevation {
                        format!("Min {raw_min:.0} · Max {raw_max:.0} {unit}")
                    } else if active == TelemetryStream::Speed {
                        format!("Avg {avg_val:.1} · Max {raw_max:.1} {unit}")
                    } else {
                        format!("Avg {avg_val:.0} · Max {raw_max:.0} {unit}")
                    };
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(summary)
                                .font(egui::FontId::proportional(10.5))
                                .color(muted),
                        )
                        .truncate(),
                    );
                });
            });

            ui.add_space(6.0);

            let total_w = ui.available_width();
            let total_h = 122.0;
            let (full_rect, resp) =
                ui.allocate_exact_size(egui::vec2(total_w, total_h), egui::Sense::hover());

            let left_pad = 36.0;
            let right_pad = 6.0;
            let top_pad = 6.0;
            let bottom_pad = 18.0;
            let plot_rect = egui::Rect::from_min_max(
                egui::pos2(full_rect.left() + left_pad, full_rect.top() + top_pad),
                egui::pos2(
                    full_rect.right() - right_pad,
                    full_rect.bottom() - bottom_pad,
                ),
            );
            let painter = ui.painter_at(full_rect);

            // Y-axis gridlines & labels (4 steps)
            let grid_stroke = egui::Stroke::new(1.0, colors.border.gamma_multiply(0.45));
            for step in 0..=3 {
                let frac = step as f32 / 3.0;
                let y = plot_rect.top() + frac * plot_rect.height();
                painter.hline(plot_rect.x_range(), y, grid_stroke);
                let val = y_max - f64::from(frac) * (y_max - y_min);
                let label = format!("{val:.0}");
                let galley = painter.layout_no_wrap(label, egui::FontId::proportional(9.5), muted);
                painter.galley(
                    egui::pos2(
                        plot_rect.left() - galley.size().x - 5.0,
                        y - galley.size().y * 0.5,
                    ),
                    galley,
                    egui::Color32::PLACEHOLDER,
                );
            }

            // X-axis ticks (5 labels)
            for step in 0..=4 {
                let frac = step as f32 / 4.0;
                let x = plot_rect.left() + frac * plot_rect.width();
                let xval = f64::from(frac) * x_max;
                let label = if use_distance_x {
                    if imperial {
                        format!("{:.0} mi", xval / 1609.344)
                    } else {
                        format!("{:.0} km", xval / 1000.0)
                    }
                } else {
                    fit::format_duration(Some(xval))
                };
                let galley = painter.layout_no_wrap(label, egui::FontId::proportional(9.5), muted);
                let lx = if step == 0 {
                    x
                } else if step == 4 {
                    (x - galley.size().x).max(plot_rect.left())
                } else {
                    x - galley.size().x * 0.5
                };
                painter.galley(
                    egui::pos2(lx, plot_rect.bottom() + 4.0),
                    galley,
                    egui::Color32::PLACEHOLDER,
                );
            }

            // Faint elevation silhouette backdrop behind non-elevation charts (Strava/Garmin style)
            if active != TelemetryStream::Elevation && telemetry.has_elevation {
                let elev_samples: Vec<(f64, f64)> = telemetry
                    .points
                    .iter()
                    .filter_map(|pt| {
                        let e = pt.altitude_m?;
                        let x = if use_distance_x {
                            pt.distance_m.unwrap_or(0.0)
                        } else {
                            pt.elapsed_secs
                        };
                        Some((x, e))
                    })
                    .collect();
                if elev_samples.len() >= 2 {
                    let e_min = elev_samples
                        .iter()
                        .map(|(_, e)| *e)
                        .fold(f64::INFINITY, f64::min);
                    let e_max = elev_samples
                        .iter()
                        .map(|(_, e)| *e)
                        .fold(f64::NEG_INFINITY, f64::max);
                    let e_span = (e_max - e_min).max(1.0);
                    let elev_pts: Vec<egui::Pos2> = elev_samples
                        .iter()
                        .map(|&(x, e)| {
                            let fx = (x / x_max).clamp(0.0, 1.0) as f32;
                            let fy = ((e - e_min) / e_span).clamp(0.0, 1.0) as f32;
                            egui::pos2(
                                plot_rect.left() + fx * plot_rect.width(),
                                plot_rect.bottom() - fy * plot_rect.height() * 0.82,
                            )
                        })
                        .collect();
                    paint_area_under_curve(
                        &painter,
                        &elev_pts,
                        plot_rect.bottom(),
                        colors.primary.background.gamma_multiply(0.14),
                        colors.primary.background.gamma_multiply(0.02),
                    );
                    painter.add(egui::Shape::line(
                        elev_pts,
                        egui::Stroke::new(1.1, colors.primary.background.gamma_multiply(0.32)),
                    ));
                }
            }

            // Project active series
            let screen_pts: Vec<(usize, egui::Pos2)> = samples
                .iter()
                .map(|&(idx, x, y)| {
                    let fx = (x / x_max).clamp(0.0, 1.0) as f32;
                    let fy = ((y - y_min) / (y_max - y_min)).clamp(0.0, 1.0) as f32;
                    (
                        idx,
                        egui::pos2(
                            plot_rect.left() + fx * plot_rect.width(),
                            plot_rect.bottom() - fy * plot_rect.height(),
                        ),
                    )
                })
                .collect();

            let curve_pts: Vec<egui::Pos2> = screen_pts.iter().map(|(_, p)| *p).collect();
            paint_area_under_curve(
                &painter,
                &curve_pts,
                plot_rect.bottom(),
                accent.gamma_multiply(0.24),
                accent.gamma_multiply(0.02),
            );
            painter.add(egui::Shape::line(curve_pts, egui::Stroke::new(2.0, accent)));

            // Pointer scrub inside plot
            if let Some(pointer) = resp.hover_pos()
                && plot_rect.expand(6.0).contains(pointer)
            {
                let mut best: Option<(usize, f32)> = None;
                for &(idx, pos) in &screen_pts {
                    let dx = (pos.x - pointer.x).abs();
                    if best.is_none_or(|(_, bdx)| dx < bdx) {
                        best = Some((idx, dx));
                    }
                }
                chart_hover = best.map(|(idx, _)| idx);
            }

            // Crosshair + synced floating readout pill
            let active_hover = chart_hover.or(hover_idx);
            if let Some(hidx) = active_hover
                && let Some(&(_, pos)) = screen_pts.iter().find(|&&(i, _)| i == hidx)
                && let Some(pt) = telemetry.points.get(hidx)
            {
                painter.vline(
                    pos.x,
                    plot_rect.y_range(),
                    egui::Stroke::new(1.0, colors.foreground.gamma_multiply(0.45)),
                );
                painter.circle_filled(pos, 4.0, egui::Color32::WHITE);
                painter.circle_stroke(pos, 4.0, egui::Stroke::new(2.0, accent));

                let mut readout_parts = Vec::new();
                if let Some(d) = pt.distance_m {
                    readout_parts.push(fit::format_distance(Some(d), imperial));
                }
                readout_parts.push(fit::format_duration(Some(pt.elapsed_secs)));
                if let Some(alt) = pt.altitude_m {
                    readout_parts.push(fit::format_ascent(Some(alt), imperial));
                }
                if let Some(spd) = pt.speed_mps {
                    readout_parts.push(fit::format_speed(Some(spd), imperial));
                }
                if let Some(hr) = pt.hr_bpm {
                    readout_parts.push(format!("{hr} bpm"));
                }
                if active == TelemetryStream::Power
                    && let Some(w) = pt.power_w
                {
                    readout_parts.push(format!("{w} W"));
                } else if active == TelemetryStream::Cadence
                    && let Some(cad) = pt.cadence_rpm
                {
                    readout_parts.push(format!("{cad} rpm"));
                }

                let text = readout_parts.join(" · ");
                let galley = painter.layout_no_wrap(
                    text,
                    egui::FontId::proportional(9.5),
                    colors.foreground,
                );
                let pill_w = galley.size().x + 12.0;
                let pill_h = galley.size().y + 6.0;
                let pill_x = (pos.x - pill_w * 0.5)
                    .clamp(plot_rect.left() + 2.0, plot_rect.right() - pill_w - 2.0);
                let pill_rect = egui::Rect::from_min_size(
                    egui::pos2(pill_x, plot_rect.top() + 2.0),
                    egui::vec2(pill_w, pill_h),
                );
                painter.rect_filled(
                    pill_rect,
                    egui::CornerRadius::same(4),
                    colors.background.gamma_multiply(0.92),
                );
                painter.rect_stroke(
                    pill_rect,
                    egui::CornerRadius::same(4),
                    egui::Stroke::new(1.0, colors.border),
                    egui::StrokeKind::Inside,
                );
                painter.galley(
                    egui::pos2(pill_rect.left() + 6.0, pill_rect.top() + 3.0),
                    galley,
                    egui::Color32::PLACEHOLDER,
                );
            }
        });

    chart_hover
}

fn paint_sensor_row(ui: &mut egui::Ui, telemetry: &ActivityTelemetry, field_w: f32) {
    let theme = tokens(ui.ctx());
    let colors = &theme.colors;
    let muted = colors.muted_foreground;
    let card_fill = colors.secondary.background.gamma_multiply(0.45);
    let card_stroke = egui::Stroke::new(1.0, colors.border);

    let s = &telemetry.sensors;
    let mut items: Vec<(&str, String)> = Vec::new();
    if let Some(cad) = s.avg_cadence_rpm {
        items.push(("Avg Cadence", format!("{cad} rpm")));
    }
    if let Some(pwr) = s.avg_power_w {
        items.push(("Avg Power", format!("{pwr} W")));
    }
    if let Some(np) = s.normalized_power_w {
        items.push(("Norm Power", format!("{np} W")));
    }
    if let Some(kcal) = s.calories_kcal {
        items.push(("Calories", format!("{kcal} kcal")));
    }
    if items.len() < 4
        && let Some(max_hr) = s.max_hr_bpm
    {
        items.push(("Max HR", format!("{max_hr} bpm")));
    }
    if items.is_empty() {
        return;
    }
    items.truncate(4);

    let count = items.len();
    let gap = 6.0;
    let col_w = ((field_w - gap * (count.saturating_sub(1) as f32)) / count as f32)
        .floor()
        .max(64.0);
    let last_w = (field_w
        - col_w * (count.saturating_sub(1) as f32)
        - gap * (count.saturating_sub(1) as f32))
        .max(64.0);

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for (i, (label, val)) in items.iter().enumerate() {
            let w = if i + 1 == count { last_w } else { col_w };
            paint_grid_card(ui, w, 40.0, card_fill, card_stroke, |ui| {
                paint_metric_tile(ui, label, val, 13.0, false, colors.foreground, muted);
            });
        }
    });
}

fn paint_laps_disclosure(
    ui: &mut egui::Ui,
    sha: &str,
    telemetry: &ActivityTelemetry,
    field_w: f32,
    imperial: bool,
) {
    let theme = tokens(ui.ctx());
    let colors = &theme.colors;
    let muted = colors.muted_foreground;

    egui::Frame::NONE
        .fill(colors.secondary.background.gamma_multiply(0.32))
        .stroke(egui::Stroke::new(1.0, colors.border))
        .corner_radius(egui::CornerRadius::same(8))
        .inner_margin(egui::Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.set_width((field_w - 20.0).max(160.0));
            Disclosure::new(format!("Laps ({})", telemetry.laps.len()))
                .id_salt(("ride-laps-disclosure", sha))
                .size(Size::Small)
                .gap(6.0)
                .show(ui, |ui| {
                    let row_w = ui.available_width();
                    let col_w = [26.0, 74.0, 72.0, 82.0, 68.0];
                    let last_w = (row_w - col_w.iter().sum::<f32>()).max(48.0);

                    // Header row
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        for (w, title) in [
                            (col_w[0], "#"),
                            (col_w[1], "Distance"),
                            (col_w[2], "Time"),
                            (col_w[3], "Avg Speed"),
                            (col_w[4], "Avg HR"),
                            (last_w, "Ascent"),
                        ] {
                            ui.add_sized(
                                egui::vec2(w, 16.0),
                                egui::Label::new(
                                    egui::RichText::new(title)
                                        .font(egui::FontId::proportional(10.0))
                                        .color(muted),
                                ),
                            );
                        }
                    });
                    ui.add_space(2.0);
                    for (idx, lap) in telemetry.laps.iter().enumerate() {
                        let bg = if idx % 2 == 1 {
                            colors.secondary.background.gamma_multiply(0.35)
                        } else {
                            egui::Color32::TRANSPARENT
                        };
                        egui::Frame::NONE
                            .fill(bg)
                            .corner_radius(egui::CornerRadius::same(3))
                            .inner_margin(egui::Margin::symmetric(0, 2))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 0.0;
                                    let hr = lap
                                        .avg_hr_bpm
                                        .map(|b| format!("{b} bpm"))
                                        .unwrap_or_else(|| "—".to_owned());
                                    let cells = [
                                        (col_w[0], lap.index.to_string(), muted),
                                        (
                                            col_w[1],
                                            fit::format_distance(lap.distance_m, imperial),
                                            colors.foreground,
                                        ),
                                        (
                                            col_w[2],
                                            fit::format_duration(lap.duration_secs),
                                            colors.foreground,
                                        ),
                                        (
                                            col_w[3],
                                            fit::format_speed(lap.avg_speed_mps, imperial),
                                            colors.foreground,
                                        ),
                                        (col_w[4], hr, colors.foreground),
                                        (
                                            last_w,
                                            fit::format_ascent(lap.ascent_m, imperial),
                                            colors.foreground,
                                        ),
                                    ];
                                    for (w, text, col) in cells {
                                        ui.add_sized(
                                            egui::vec2(w, 16.0),
                                            egui::Label::new(
                                                egui::RichText::new(text)
                                                    .font(egui::FontId::proportional(10.5))
                                                    .color(col),
                                            )
                                            .truncate(),
                                        );
                                    }
                                });
                            });
                    }
                });
        });
}

/// Paints a smooth vertical-gradient translucent area fill under an arbitrary (possibly concave)
/// polyline using a triangle-strip `Mesh`.
fn paint_area_under_curve(
    painter: &egui::Painter,
    pts: &[egui::Pos2],
    baseline_y: f32,
    top_color: egui::Color32,
    bottom_color: egui::Color32,
) {
    if pts.len() < 2 {
        return;
    }
    let mut mesh = Mesh::default();
    mesh.vertices.reserve(pts.len() * 2);
    mesh.indices.reserve((pts.len() - 1) * 6);
    for (i, &p) in pts.iter().enumerate() {
        mesh.vertices.push(Vertex {
            pos: p,
            uv: egui::epaint::WHITE_UV,
            color: top_color,
        });
        mesh.vertices.push(Vertex {
            pos: egui::pos2(p.x, baseline_y),
            uv: egui::epaint::WHITE_UV,
            color: bottom_color,
        });
        if i > 0 {
            let base = ((i - 1) * 2) as u32;
            mesh.indices.extend_from_slice(&[
                base,
                base + 1,
                base + 2,
                base + 1,
                base + 3,
                base + 2,
            ]);
        }
    }
    painter.add(egui::Shape::mesh(mesh));
}

#[allow(clippy::too_many_arguments)]
fn paint_mini_pill(
    ui: &mut egui::Ui,
    label: &str,
    selected: bool,
    active_bg: egui::Color32,
    active_fg: egui::Color32,
    idle_bg: egui::Color32,
    idle_border: egui::Color32,
    idle_fg: egui::Color32,
) -> egui::Response {
    paint_tinted_pill(
        ui,
        label,
        selected,
        active_bg,
        active_fg,
        active_bg,
        idle_bg,
        idle_border,
        idle_fg,
    )
}

#[allow(clippy::too_many_arguments)]
fn paint_tinted_pill(
    ui: &mut egui::Ui,
    label: &str,
    selected: bool,
    active_bg: egui::Color32,
    active_fg: egui::Color32,
    active_border: egui::Color32,
    idle_bg: egui::Color32,
    idle_border: egui::Color32,
    idle_fg: egui::Color32,
) -> egui::Response {
    let font = egui::FontId::new(
        10.0,
        if selected {
            egui::FontFamily::Name("inter-semibold".into())
        } else {
            egui::FontFamily::Proportional
        },
    );
    let fg = if selected { active_fg } else { idle_fg };
    let galley = ui.painter().layout_no_wrap(label.to_owned(), font, fg);
    let size = egui::vec2((galley.size().x + 12.0).ceil(), 19.0);
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    let bg = if selected {
        active_bg
    } else if resp.hovered() {
        idle_bg
    } else {
        idle_bg.gamma_multiply(0.55)
    };
    let border = if selected { active_border } else { idle_border };
    let painter = ui.painter();
    painter.rect_filled(rect, egui::CornerRadius::same(4), bg);
    painter.rect_stroke(
        rect,
        egui::CornerRadius::same(4),
        egui::Stroke::new(1.0, border),
        egui::StrokeKind::Inside,
    );
    painter.galley(
        egui::pos2(
            (rect.center().x - galley.size().x * 0.5).round(),
            (rect.center().y - galley.size().y * 0.5).round(),
        ),
        galley,
        egui::Color32::PLACEHOLDER,
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn route_point_value(pt: &TrackPoint, mode: RouteColorMode) -> Option<f64> {
    match mode {
        RouteColorMode::Solid => None,
        RouteColorMode::Elevation => pt.altitude_m,
        RouteColorMode::Speed => pt.speed_mps,
        RouteColorMode::HeartRate => pt.hr_bpm.map(f64::from),
    }
}

fn route_metric_range(
    projected: &[(usize, egui::Pos2, &TrackPoint)],
    mode: RouteColorMode,
) -> Option<(f64, f64)> {
    if mode == RouteColorMode::Solid {
        return None;
    }
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    for &(_, _, pt) in projected {
        if let Some(v) = route_point_value(pt, mode) {
            lo = lo.min(v);
            hi = hi.max(v);
        }
    }
    if lo.is_finite() && hi.is_finite() {
        Some((lo, hi))
    } else {
        None
    }
}

fn gradient_color(t: f32, mode: RouteColorMode) -> egui::Color32 {
    let t = t.clamp(0.0, 1.0);
    let (a, b, c) = match mode {
        RouteColorMode::HeartRate => (CHART_CYAN, CHART_AMBER, CHART_ROSE),
        RouteColorMode::Speed => (CHART_VIOLET, CHART_CYAN, CHART_GREEN),
        _ => (CHART_GREEN, CHART_CYAN, CHART_ROSE),
    };
    if t < 0.5 {
        lerp_color(a, b, t * 2.0)
    } else {
        lerp_color(b, c, (t - 0.5) * 2.0)
    }
}

fn lerp_color(a: egui::Color32, b: egui::Color32, t: f32) -> egui::Color32 {
    let u = t.clamp(0.0, 1.0);
    let mix = |x: u8, y: u8| -> u8 { ((1.0 - u) * f32::from(x) + u * f32::from(y)).round() as u8 };
    egui::Color32::from_rgb(mix(a.r(), b.r()), mix(a.g(), b.g()), mix(a.b(), b.b()))
}

fn stream_color(stream: TelemetryStream, primary: egui::Color32) -> egui::Color32 {
    match stream {
        TelemetryStream::Elevation => primary,
        TelemetryStream::Speed => CHART_CYAN,
        TelemetryStream::HeartRate => CHART_ROSE,
        TelemetryStream::Cadence => CHART_VIOLET,
        TelemetryStream::Power => CHART_AMBER,
    }
}

fn stream_unit(stream: TelemetryStream, imperial: bool) -> &'static str {
    match stream {
        TelemetryStream::Elevation => {
            if imperial {
                "ft"
            } else {
                "m"
            }
        }
        TelemetryStream::Speed => {
            if imperial {
                "mph"
            } else {
                "km/h"
            }
        }
        TelemetryStream::HeartRate => "bpm",
        TelemetryStream::Cadence => "rpm",
        TelemetryStream::Power => "W",
    }
}

fn stream_display_value(pt: &TrackPoint, stream: TelemetryStream, imperial: bool) -> Option<f64> {
    match stream {
        TelemetryStream::Elevation => pt
            .altitude_m
            .map(|m| if imperial { m * 3.280_84 } else { m }),
        TelemetryStream::Speed => pt
            .speed_mps
            .map(|v| if imperial { v * 2.236_936 } else { v * 3.6 }),
        TelemetryStream::HeartRate => pt.hr_bpm.map(f64::from),
        TelemetryStream::Cadence => pt.cadence_rpm.map(f64::from),
        TelemetryStream::Power => pt.power_w.map(f64::from),
    }
}
