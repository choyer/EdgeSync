//! Sidebar device hardware card: realistic head-on Garmin Edge model illustrations,
//! Lucide-style colourized battery indicator icon, telemetry counters, storage bar, and Eject button.

use egui::{
    Align2, Color32, CornerRadius, FontId, Rect, Sense, Shape, Stroke, StrokeKind, Vec2, pos2, vec2,
};
use fastframe_ui::{Button, Icon, Label, Progress, Separator, Tag, TextRole, Tint, tokens};

use crate::app::EdgeSyncApp;
use crate::device::{
    BatteryStatus, DeviceState, MountTarget, MountedDevice, StorageInfo, format_bytes,
};
use crate::icon::ui_icon;
use crate::ui::device_illustrations::{
    EdgeModel, OutlineMode, paint_edge_device, paint_unknown_device_shadow,
};

/// Renders the device hardware card at the top of the sidebar.
pub fn show_sidebar_device(app: &mut EdgeSyncApp, ui: &mut egui::Ui) {
    let theme = tokens(ui.ctx());
    let colors = &theme.colors;

    let card_fill = colors.group_box.background;
    let card_border = colors.border;

    egui::Frame::NONE
        .fill(card_fill)
        .stroke(Stroke::new(1.0, card_border))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin::same(9))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());

            match app.device_state.clone() {
                DeviceState::Connected(dev) => {
                    show_connected_card(app, ui, &dev);
                }
                DeviceState::Unmounted {
                    target,
                    label,
                    model,
                } => {
                    show_unmounted_card(app, ui, &target, &label, &model);
                }
                DeviceState::Disconnected => {
                    show_disconnected_card(ui);
                }
            }
        });
}

fn show_connected_card(app: &mut EdgeSyncApp, ui: &mut egui::Ui, dev: &MountedDevice) {
    let theme = tokens(ui.ctx());
    let colors = &theme.colors;
    let total = app.activities.len();
    let new_rides = app.unsynced_count();
    let synced = total.saturating_sub(new_rides);
    let syncing = app.sync_progress.is_some();
    let is_busy = syncing
        || app.reconcile_in_progress
        || app.eject_in_progress
        || app.backup_in_progress
        || app.delete_in_progress
        || app.course_transfer_in_progress;

    // Head-on front elevation illustration matched to the connected Garmin Edge model
    let model = EdgeModel::from_device_name(&dev.name);
    ui.vertical_centered(|ui| {
        paint_edge_device(
            ui,
            model,
            OutlineMode::Connected {
                new_rides,
                synced_rides: synced,
                total_rides: total,
                syncing,
            },
        );
    });

    ui.add_space(5.0);

    // Device name + live status dot + colourized battery indicator
    ui.horizontal(|ui| {
        paint_status_dot(ui, colors.success.background);
        ui.add(
            Label::new(dev.name.as_str())
                .font(TextRole::Title)
                .text_size(15.0),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            paint_battery_icon(ui, dev.battery);
        });
    });

    ui.add_space(3.0);

    // Key hardware spec rows: Serial & Firmware
    let serial = dev.unit_id.as_deref().unwrap_or("—");
    let firmware = dev
        .software_version
        .as_deref()
        .map(|v| format!("v{v}"))
        .unwrap_or_else(|| "—".to_owned());

    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        spec_row(ui, "Serial", serial);
        spec_row(ui, "Firmware", &firmware);
    });

    ui.add_space(6.0);

    // Activity counters strip: New / Synced / Stored
    let new_color = if new_rides > 0 {
        colors.warning.background
    } else {
        colors.muted_foreground
    };
    let synced_color = if synced > 0 {
        colors.success.background
    } else {
        colors.muted_foreground
    };
    let total_color = colors.foreground;

    let strip_w = ui.available_width();
    let gap = 5.0;
    let cell_w = ((strip_w - gap * 2.0) / 3.0).floor().max(48.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        metric_cell(ui, cell_w, "New", &new_rides.to_string(), new_color);
        metric_cell(ui, cell_w, "Synced", &synced.to_string(), synced_color);
        metric_cell(ui, cell_w, "Stored", &total.to_string(), total_color);
    });

    // Storage space thin linebar (when available)
    if let Some(storage) = dev.storage {
        ui.add_space(6.0);
        paint_storage_bar(ui, storage);
    }

    // Compact Eject button anchored cleanly at the bottom of the device box
    if !dev.is_custom_dir() {
        ui.add_space(6.0);
        ui.add(Separator::horizontal());
        ui.add_space(6.0);
        let btn_w = ui.available_width();
        let eject_tip = if dev.is_mtp() {
            "Safely unmount the Garmin Edge MTP session before unplugging USB"
        } else {
            "Flush writes, unmount, and safely power off the Garmin Edge"
        };
        let eject_clicked = ui
            .add(
                Button::new("Eject")
                    .icon(ui_icon(Icon::LogOut))
                    .tint(Tint::Warning)
                    .small()
                    .min_width(btn_w)
                    .loading(app.eject_in_progress)
                    .disabled(is_busy)
                    .tooltip(eject_tip),
            )
            .clicked();
        if eject_clicked {
            app.eject_current_device();
        }
    }
}

fn show_unmounted_card(
    app: &mut EdgeSyncApp,
    ui: &mut egui::Ui,
    target: &MountTarget,
    label: &str,
    model: &str,
) {
    let theme = tokens(ui.ctx());
    let colors = &theme.colors;

    ui.vertical_centered(|ui| {
        paint_edge_device(
            ui,
            EdgeModel::from_device_name(model),
            OutlineMode::Unmounted,
        );
    });

    ui.add_space(5.0);
    ui.horizontal(|ui| {
        paint_status_dot(ui, colors.warning.background);
        ui.add(Label::new(model).font(TextRole::Title).text_size(15.0));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            paint_battery_icon(ui, BatteryStatus::UsbCharging);
        });
    });
    ui.add_space(3.0);
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        if target.is_mtp() {
            spec_row(ui, "Protocol", "MTP (GVFS)");
        } else {
            spec_row(ui, "Volume", label);
            spec_row(ui, "Device", target.as_str());
        }
    });

    ui.add_space(6.0);
    ui.horizontal(|ui| {
        let busy = app.mount_in_progress;
        if ui
            .add(
                Button::primary("Mount Device")
                    .icon(ui_icon(Icon::Folder))
                    .small()
                    .disabled(busy),
            )
            .clicked()
        {
            app.mount_detected_device(target.clone());
        }
        if busy {
            ui.add_space(4.0);
            ui.add(Progress::new().small());
        }
    });
}

fn show_disconnected_card(ui: &mut egui::Ui) {
    let theme = tokens(ui.ctx());
    let colors = &theme.colors;

    ui.vertical_centered(|ui| {
        paint_unknown_device_shadow(ui);
        ui.add_space(5.0);
        ui.add(Tag::new("No Device Connected").small());
        ui.add_space(2.0);
        ui.add(
            Label::new("Connect Garmin Edge via USB")
                .font(TextRole::Caption)
                .color(colors.muted_foreground),
        );
    });
}

/// Paints a generous Lucide-style battery icon (`42 × 20 pt`) with a colourized charge
/// fill inside and either the live battery percentage (when reported by the device) or
/// a crisp charging bolt (when charging over USB Mass Storage).
fn paint_battery_icon(ui: &mut egui::Ui, status: BatteryStatus) {
    let theme = tokens(ui.ctx());
    let colors = &theme.colors;

    let size = vec2(42.0, 20.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter_at(rect);

    let stroke_w = 1.65;
    let body = Rect::from_min_max(
        pos2(rect.left() + 1.0, rect.top() + 2.0),
        pos2(rect.right() - 5.0, rect.bottom() - 2.0),
    );
    let body_radius = CornerRadius::same(4);

    let (outline_col, fill_col, fill_frac, inside_text, show_bolt, tooltip) = match status {
        BatteryStatus::Level { percent, charging } => {
            let col = if percent >= 60 {
                colors.success.background
            } else if percent >= 25 {
                colors.warning.background
            } else {
                colors.danger.background
            };
            let tip = if charging {
                format!("Battery: {percent}% (Charging)")
            } else {
                format!("Battery: {percent}%")
            };
            (
                colors.foreground,
                Some(col),
                f32::from(percent) / 100.0,
                Some(format!("{percent}%")),
                charging,
                tip,
            )
        }
        BatteryStatus::UsbCharging => (
            colors.foreground,
            Some(colors.success.background),
            1.0,
            None,
            true,
            "Charging via USB (device does not report exact % over USB Mass Storage)".to_owned(),
        ),
        BatteryStatus::Unavailable => (
            colors.muted_foreground.gamma_multiply(0.65),
            None,
            0.0,
            Some("—".to_owned()),
            false,
            "Battery status unavailable for custom folder".to_owned(),
        ),
    };

    // Colourized interior charge bar
    if let Some(col) = fill_col {
        let inner = body.shrink(stroke_w + 1.1);
        if inner.width() > 2.0 && inner.height() > 2.0 {
            let fill_w = (inner.width() * fill_frac.clamp(0.08, 1.0)).min(inner.width());
            let fill_rect = Rect::from_min_size(inner.min, vec2(fill_w, inner.height()));
            let alpha = if matches!(status, BatteryStatus::UsbCharging) {
                0.32
            } else {
                0.78
            };
            p.rect_filled(fill_rect, CornerRadius::same(2), col.gamma_multiply(alpha));
        }
    }

    // Battery body outline (Lucide round-corner style)
    p.rect_stroke(
        body,
        body_radius,
        Stroke::new(stroke_w, outline_col),
        StrokeKind::Middle,
    );

    // Positive terminal nub on right side
    let nub_x = rect.right() - 1.5;
    p.line_segment(
        [
            pos2(nub_x, body.center().y - 3.5),
            pos2(nub_x, body.center().y + 3.5),
        ],
        Stroke::new(2.2, outline_col),
    );

    // Center percentage readout or charging bolt inside the battery
    let center = body.center();
    match (inside_text, show_bolt) {
        (Some(pct), false) => {
            p.text(
                center,
                Align2::CENTER_CENTER,
                pct,
                FontId::monospace(9.5),
                colors.foreground,
            );
        }
        (Some(pct), true) => {
            // Compact bolt left + percentage right
            let bx = body.left() + 8.0;
            paint_bolt(&p, pos2(bx, center.y), 4.0, colors.foreground);
            p.text(
                pos2(center.x + 3.5, center.y),
                Align2::CENTER_CENTER,
                pct,
                FontId::monospace(8.5),
                colors.foreground,
            );
        }
        (None, true) => {
            paint_bolt(&p, center, 5.2, colors.success.background);
        }
        (None, false) => {}
    }

    resp.on_hover_text(tooltip);
}

fn paint_bolt(p: &egui::Painter, center: egui::Pos2, half_h: f32, color: Color32) {
    let w = half_h * 0.62;
    let pts = vec![
        pos2(center.x + w * 0.25, center.y - half_h),
        pos2(center.x - w, center.y + half_h * 0.08),
        pos2(center.x + w * 0.05, center.y + half_h * 0.08),
        pos2(center.x - w * 0.25, center.y + half_h),
        pos2(center.x + w, center.y - half_h * 0.08),
        pos2(center.x - w * 0.05, center.y - half_h * 0.08),
    ];
    p.add(Shape::line(pts, Stroke::new(1.5, color)));
}

fn spec_row(ui: &mut egui::Ui, label: &str, value: &str) {
    let muted = tokens(ui.ctx()).colors.muted_foreground;
    ui.horizontal(|ui| {
        ui.add(Label::new(label).font(TextRole::Caption).color(muted));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add(Label::new(value).font(TextRole::Caption));
        });
    });
}

fn metric_cell(ui: &mut egui::Ui, width: f32, label: &str, value: &str, value_color: Color32) {
    let theme = tokens(ui.ctx());
    let colors = &theme.colors;
    let height = 32.0;
    let (rect, _resp) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let p = ui.painter_at(rect);

    p.rect(
        rect,
        CornerRadius::same(6),
        colors.secondary.background.gamma_multiply(0.55),
        Stroke::new(1.0, colors.border.gamma_multiply(0.7)),
        StrokeKind::Inside,
    );

    p.text(
        pos2(rect.center().x, rect.top() + 11.0),
        Align2::CENTER_CENTER,
        value,
        FontId::proportional(13.0),
        value_color,
    );
    p.text(
        pos2(rect.center().x, rect.bottom() - 8.5),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(10.0),
        colors.muted_foreground,
    );
}

fn paint_storage_bar(ui: &mut egui::Ui, storage: StorageInfo) {
    let theme = tokens(ui.ctx());
    let colors = &theme.colors;
    let frac = storage.used_fraction();
    let pct = (frac * 100.0).round() as u32;

    ui.horizontal(|ui| {
        ui.add(
            Label::new("Storage")
                .font(TextRole::Caption)
                .color(colors.muted_foreground),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add(Label::new(storage.summary()).font(TextRole::Caption));
        });
    });

    ui.add_space(2.0);

    let bar_h = 5.0;
    let desired = Vec2::new(ui.available_width(), bar_h);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::hover());
    let radius = CornerRadius::same(3);

    let fill_color = if frac >= 0.90 {
        colors.danger.background
    } else if frac >= 0.75 {
        colors.warning.background
    } else {
        colors.primary.background
    };

    let p = ui.painter();
    p.rect_filled(rect, radius, colors.secondary.background);
    if frac > 0.0 {
        let filled_w = (rect.width() * frac).max(bar_h).min(rect.width());
        let filled_rect = Rect::from_min_size(rect.min, vec2(filled_w, rect.height()));
        p.rect_filled(filled_rect, radius, fill_color);
    }

    resp.on_hover_text(format!(
        "{pct}% used · {} free of {}",
        format_bytes(storage.avail_bytes),
        format_bytes(storage.total_bytes),
    ));
}

/// Paints a small colored status indicator dot inline.
pub fn paint_status_dot(ui: &mut egui::Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
    ui.painter().circle_filled(rect.center(), 3.5, color);
}
