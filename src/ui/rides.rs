//! Rides view: empty/unmounted states, attached toolbar, and `fastframe-ui` rides table.

use fastframe_ui::{
    AlertDialog, AlertDialogAction, Badge, Button, Column, Dialog, Empty, Icon, Input, Label, Menu,
    MenuItem, Picker, PickerOption, Progress, ScrollbarMode, Separator, Sheet, SheetPlacement,
    Size, Skeleton, Tab, TabBar, TabBarConfiguration, TabBarStyle, TabConfiguration, TabMetrics,
    Table, TableCell, TableDelegate, TableHeaderConfiguration, TableRowConfiguration, TableStyle,
    Tag, TextRole, Textarea, Toggle, Toolbar, tab_bar_styles, tokens,
};

use crate::activity_icons::{ActivityCategory, ActivityIcon};
use crate::app::{
    ActivityViewSource, AuthState, EdgeSyncApp, EditSheetTab, RideUploadStatus, StravaAuthState,
};
use crate::device::{self, DeviceState};
use crate::fit;
use crate::icon::{StatIcon, activity_icon, stat_icon, ui_icon};
use crate::ledger::SyncSource;
use crate::workflows::{self, ActivityStatusFilter, TITLE_TEMPLATE_PRESETS};

/// Compact vertically-centered empty state that fits cleanly inside `fastframe-ui`'s
/// `Table` empty slot (`120px` clipped height) without bottom text cutoff.
pub(crate) fn paint_table_empty_state(ui: &mut egui::Ui, icon: Icon, title: &str, desc: &str) {
    let theme = tokens(ui.ctx());
    let colors = &theme.colors;
    let muted = colors.muted_foreground;
    let top_pad = ((ui.available_height() - 68.0) / 2.0).max(10.0);
    ui.vertical_centered(|ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.add_space(top_pad);
        ui.add(icon.size(20.0).color(muted));
        ui.add(egui::Label::new(
            egui::RichText::new(title)
                .font(egui::FontId::new(
                    14.0,
                    egui::FontFamily::Name("inter-semibold".into()),
                ))
                .color(colors.foreground),
        ));
        ui.add(
            egui::Label::new(
                egui::RichText::new(desc)
                    .font(egui::FontId::proportional(12.5))
                    .color(muted),
            )
            .wrap(),
        );
    });
}

/// Renders the primary Rides tab (device detection state or offline local archive + activities table).
pub fn show(app: &mut EdgeSyncApp, ui: &mut egui::Ui) {
    if app.activity_source == ActivityViewSource::Archive {
        show_activities_table(app, ui);
        return;
    }

    match app.device_state.clone() {
        DeviceState::Disconnected => {
            Empty::new()
                .icon(ui_icon(Icon::Search))
                .title("No Garmin Edge detected")
                .description(
                    "Connect your Garmin Edge via USB. EdgeSync watches for Garmin \
                     USB Mass Storage volumes automatically.",
                )
                .min_height(320.0)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if ui
                            .add(Button::primary("Scan Again").icon(ui_icon(Icon::RefreshCw)))
                            .clicked()
                        {
                            app.poll_device_now();
                        }
                        if ui
                            .add(Button::new("Browse Local Archive").icon(ui_icon(Icon::Folder)))
                            .clicked()
                        {
                            app.set_activity_source(ActivityViewSource::Archive);
                        }
                        if ui
                            .add(
                                Button::new("Configure Custom Folder")
                                    .icon(ui_icon(Icon::Settings)),
                            )
                            .clicked()
                        {
                            app.navigate_to(crate::app::ActiveTab::Settings);
                        }
                    });
                });
        }
        DeviceState::Unmounted {
            target,
            label,
            model,
        } => {
            let desc = format!(
                "Detected {} device at {}, but it is not mounted yet. \
                 Click below to mount it safely with {}.",
                target.kind_label(),
                target.as_str(),
                target.helper_name(),
            );
            Empty::new()
                .icon(ui_icon(Icon::Folder))
                .title(format!("{model} plugged in ({label})"))
                .description(desc)
                .min_height(320.0)
                .show(ui, |ui| {
                    let busy = app.mount_in_progress;
                    ui.horizontal(|ui| {
                        if ui
                            .add(
                                Button::primary("Mount Device")
                                    .icon(ui_icon(Icon::Folder))
                                    .disabled(busy),
                            )
                            .clicked()
                        {
                            app.mount_detected_device(target.clone());
                        }
                        if ui
                            .add(Button::new("Browse Local Archive").icon(ui_icon(Icon::Clock)))
                            .clicked()
                        {
                            app.set_activity_source(ActivityViewSource::Archive);
                        }
                    });
                    if busy {
                        ui.add_space(8.0);
                        ui.add(Progress::new().small());
                    }
                });
        }
        DeviceState::Connected(_) => {
            show_activities_table(app, ui);
        }
    }
}

fn show_activities_table(app: &mut EdgeSyncApp, ui: &mut egui::Ui) {
    let in_archive = app.activity_source == ActivityViewSource::Archive;
    let unsynced_count = if in_archive {
        app.archive_activities
            .iter()
            .filter(|r| app.is_ride_unsynced(&r.sha256))
            .count()
    } else {
        app.unsynced_count()
    };
    let selected_count = app.selected_rides.len();
    let is_signed_in = matches!(app.auth_state, AuthState::SignedIn { .. });
    let can_sync = app.has_ready_sync_destination();
    let can_reconcile = app.settings.sync_garmin_enabled && is_signed_in;
    let is_syncing = app.sync_progress.is_some();
    let is_busy = is_syncing
        || app.reconcile_in_progress
        || app.backup_in_progress
        || app.delete_in_progress
        || (in_archive && app.archive_loading);

    if app.reconcile_in_progress {
        ui.horizontal(|ui| {
            ui.add(Progress::new().small());
            ui.add_space(6.0);
            ui.add(
                Label::new("Checking existing activities on Garmin Connect…")
                    .font(TextRole::Caption),
            );
        });
        ui.add_space(8.0);
    }

    // Active upload progress bar
    if let Some(prog) = &app.sync_progress {
        let fraction = if prog.total > 0 {
            prog.completed as f32 / prog.total as f32
        } else {
            0.0
        };
        ui.horizontal(|ui| {
            ui.add(Progress::new().small());
            ui.add_space(6.0);
            ui.add(
                Label::new(format!(
                    "Uploading ({}/{}) — {}",
                    prog.current_index + 1,
                    prog.total,
                    prog.current_filename
                ))
                .font(TextRole::Caption),
            );
            ui.add_space(12.0);
            ui.add(
                egui::ProgressBar::new(fraction)
                    .desired_width(180.0)
                    .show_percentage(),
            );
        });
        ui.add_space(8.0);
    }

    // Compact Monthly & Year-to-Date summary strip
    let summaries = workflows::compute_activity_summaries(
        app.active_activities(),
        &app.ledger.backed_up,
        chrono::Local::now(),
    );
    if summaries.ytd.count > 0 || (in_archive && app.archive_loading) {
        let theme = tokens(ui.ctx());
        let colors = &theme.colors;
        let muted = colors.muted_foreground;
        let imperial = app.settings.imperial_units;
        let chip_font = egui::FontId::new(13.0, egui::FontFamily::Name("inter-semibold".into()));
        let badge_font = egui::FontId::new(11.5, egui::FontFamily::Name("inter-semibold".into()));

        // Two-part period chip: Calendar icon left cap + period label right (e.g. DEC, 2026).
        let paint_period_chip = |ui: &mut egui::Ui, label: &str, tooltip: &str| {
            let chip_h = 24.0;
            let left_w = 24.0;
            let radius = 5u8;
            let accent = colors.primary.background;
            let border = accent.gamma_multiply(0.38);
            let galley = ui
                .painter()
                .layout_no_wrap(label.to_owned(), badge_font.clone(), accent);
            let total_w = (left_w + galley.size().x + 14.0).ceil();
            let (rect, resp) =
                ui.allocate_exact_size(egui::vec2(total_w, chip_h), egui::Sense::hover());
            let painter = ui.painter();
            let split_x = rect.left() + left_w;

            painter.rect_filled(
                rect,
                egui::CornerRadius::same(radius),
                accent.gamma_multiply(0.10),
            );
            painter.rect_filled(
                egui::Rect::from_min_max(rect.min, egui::pos2(split_x, rect.bottom())),
                egui::CornerRadius {
                    nw: radius,
                    sw: radius,
                    ne: 0,
                    se: 0,
                },
                accent.gamma_multiply(0.20),
            );
            painter.rect_stroke(
                rect,
                egui::CornerRadius::same(radius),
                egui::Stroke::new(1.0, border),
                egui::StrokeKind::Inside,
            );
            painter.vline(
                split_x + 0.5,
                (rect.top() + 1.0)..=(rect.bottom() - 1.0),
                egui::Stroke::new(1.0, border),
            );

            let icon_rect = egui::Rect::from_center_size(
                egui::pos2(rect.left() + left_w / 2.0, rect.center().y),
                egui::Vec2::splat(13.0),
            );
            Icon::Calendar.paint(painter, icon_rect, accent);

            let text_pos = egui::pos2(
                split_x + 7.0,
                (rect.center().y - galley.size().y / 2.0).round(),
            );
            painter.galley(text_pos, galley, egui::Color32::PLACEHOLDER);

            resp.on_hover_text(tooltip);
        };

        // Two-part stat chip (MarkerChip style): shaded left icon cap + 1px divider + right value.
        let paint_two_part_chip =
            |ui: &mut egui::Ui, icon: StatIcon, value: String, tooltip: &str| {
                let chip_h = 24.0;
                let left_w = 24.0;
                let radius = 5u8;
                let galley =
                    ui.painter()
                        .layout_no_wrap(value, chip_font.clone(), colors.foreground);
                let total_w = (left_w + galley.size().x + 14.0).ceil();
                let (rect, resp) =
                    ui.allocate_exact_size(egui::vec2(total_w, chip_h), egui::Sense::hover());
                let painter = ui.painter();
                let split_x = rect.left() + left_w;

                // Right value background
                painter.rect_filled(
                    rect,
                    egui::CornerRadius::same(radius),
                    colors.background.gamma_multiply(0.75),
                );
                // Shaded left icon half
                painter.rect_filled(
                    egui::Rect::from_min_max(rect.min, egui::pos2(split_x, rect.bottom())),
                    egui::CornerRadius {
                        nw: radius,
                        sw: radius,
                        ne: 0,
                        se: 0,
                    },
                    colors.secondary.background,
                );
                // Outer border + vertical split rule
                painter.rect_stroke(
                    rect,
                    egui::CornerRadius::same(radius),
                    egui::Stroke::new(1.0, colors.border),
                    egui::StrokeKind::Inside,
                );
                painter.vline(
                    split_x + 0.5,
                    (rect.top() + 1.0)..=(rect.bottom() - 1.0),
                    egui::Stroke::new(1.0, colors.border),
                );

                // Right stat value centered vertically
                let text_pos = egui::pos2(
                    split_x + 7.0,
                    (rect.center().y - galley.size().y / 2.0).round(),
                );
                painter.galley(text_pos, galley, egui::Color32::PLACEHOLDER);

                // Left custom fitness metric icon centered inside shaded cap
                let icon_size = 13.5;
                let icon_rect = egui::Rect::from_center_size(
                    egui::pos2(rect.left() + left_w / 2.0, rect.center().y),
                    egui::Vec2::splat(icon_size),
                );
                stat_icon(icon)
                    .fit_to_exact_size(egui::Vec2::splat(icon_size))
                    .tint(colors.primary.background)
                    .paint_at(ui, icon_rect);

                resp.on_hover_text(tooltip);
            };

        egui::Frame::NONE
            .fill(colors.secondary.background.gamma_multiply(0.42))
            .stroke(egui::Stroke::new(1.0, colors.border))
            .corner_radius(egui::CornerRadius::same(8))
            .inner_margin(egui::Margin::symmetric(12, 7))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(5.0, 5.0);
                    if summaries.ytd.count > 0 {
                        let now_local = chrono::Local::now();
                        let month_label = now_local.format("%b").to_string().to_uppercase();
                        let month_full = now_local.format("%B %Y").to_string();
                        paint_period_chip(ui, &month_label, &format!("{month_full} Summary"));
                        paint_two_part_chip(
                            ui,
                            StatIcon::Distance,
                            fit::format_distance(Some(summaries.this_month.distance_m), imperial),
                            &format!("{month_full} Distance"),
                        );
                        paint_two_part_chip(
                            ui,
                            StatIcon::Elevation,
                            fit::format_ascent(Some(summaries.this_month.ascent_m), imperial),
                            &format!("{month_full} Elevation Gain"),
                        );
                        paint_two_part_chip(
                            ui,
                            StatIcon::Activities,
                            summaries.this_month.count.to_string(),
                            &format!("{month_full} Activities ({})", summaries.this_month.count),
                        );

                        ui.add_space(4.0);
                        ui.add(Separator::vertical().length(16.0));
                        ui.add_space(4.0);

                        paint_period_chip(
                            ui,
                            &summaries.year.to_string(),
                            &format!("{} Year-to-Date Summary", summaries.year),
                        );
                        paint_two_part_chip(
                            ui,
                            StatIcon::Distance,
                            fit::format_distance(Some(summaries.ytd.distance_m), imperial),
                            &format!("{} Year-to-Date Distance", summaries.year),
                        );
                        paint_two_part_chip(
                            ui,
                            StatIcon::Elevation,
                            fit::format_ascent(Some(summaries.ytd.ascent_m), imperial),
                            &format!("{} Year-to-Date Elevation Gain", summaries.year),
                        );
                        paint_two_part_chip(
                            ui,
                            StatIcon::Duration,
                            fit::format_duration(Some(summaries.ytd.duration_secs)),
                            &format!("{} Year-to-Date Moving Time", summaries.year),
                        );
                        paint_two_part_chip(
                            ui,
                            StatIcon::Activities,
                            summaries.ytd.count.to_string(),
                            &format!(
                                "{} Year-to-Date Activities ({})",
                                summaries.year, summaries.ytd.count
                            ),
                        );
                    } else if in_archive && app.archive_loading {
                        ui.allocate_ui_with_layout(
                            egui::vec2(ui.available_width(), 24.0),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                ui.add(Progress::new().small());
                                ui.add(
                                    Label::new("Scanning local backup archive…")
                                        .font(TextRole::Body)
                                        .color(muted),
                                );
                                ui.add_space(6.0);
                                for w in [78.0_f32, 64.0, 52.0, 84.0] {
                                    ui.add(Skeleton::new().size(egui::vec2(w, 22.0)).rounded(5.0));
                                }
                            },
                        );
                    }
                });
            });
        ui.add_space(8.0);
    }

    // Status counts for toolbar filter chips
    let mut new_count = 0usize;
    let mut synced_count = 0usize;
    let mut failed_count = 0usize;
    for ride in app.active_activities() {
        match app.ride_status(&ride.sha256) {
            RideUploadStatus::New | RideUploadStatus::Partial { .. } => new_count += 1,
            RideUploadStatus::Synced(_) => synced_count += 1,
            RideUploadStatus::Failed(_) => failed_count += 1,
            RideUploadStatus::Uploading => {}
        }
    }

    // Build filtered row indices
    let query = app.search_query.trim().to_ascii_lowercase();
    let status_filter = app.status_filter;
    let total_visible_source = app.active_activities().len();
    let filtered_indices: Vec<usize> = app
        .active_activities()
        .iter()
        .enumerate()
        .filter(|(_, ride)| {
            let status_ok = match status_filter {
                ActivityStatusFilter::All => true,
                ActivityStatusFilter::New => matches!(
                    app.ride_status(&ride.sha256),
                    RideUploadStatus::New | RideUploadStatus::Partial { .. }
                ),
                ActivityStatusFilter::Synced => {
                    matches!(app.ride_status(&ride.sha256), RideUploadStatus::Synced(_))
                }
                ActivityStatusFilter::Failed => {
                    matches!(app.ride_status(&ride.sha256), RideUploadStatus::Failed(_))
                }
            };
            if !status_ok {
                return false;
            }
            if !query.is_empty() {
                let date_str = fit::format_date(ride.started_at).to_ascii_lowercase();
                let name = ride.filename.to_ascii_lowercase();
                let sport = ride.sport.to_ascii_lowercase();
                let draft = app.ledger.get_draft(&ride.sha256);
                let icon_kind = match draft {
                    Some(d) => ActivityIcon::for_activity(
                        Some(d.sport_type.as_str()),
                        &ride.sport,
                        d.trainer,
                        d.commute,
                    ),
                    None => ActivityIcon::for_activity(None, &ride.sport, false, false),
                };
                let discipline = icon_kind.label().to_ascii_lowercase();
                let draft_match = draft.is_some_and(|d| {
                    d.title.to_ascii_lowercase().contains(&query)
                        || d.description.to_ascii_lowercase().contains(&query)
                });
                return date_str.contains(&query)
                    || name.contains(&query)
                    || sport.contains(&query)
                    || discipline.contains(&query)
                    || draft_match;
            }
            true
        })
        .map(|(i, _)| i)
        .collect();

    let mut trigger_sync_unsynced = false;
    let mut trigger_sync_selected = false;
    let mut trigger_reconcile = false;
    let mut trigger_mark_selected_synced = false;
    let mut trigger_mark_all_confirm = false;
    let mut trigger_refresh = false;
    let mut trigger_select_unsynced = false;
    let mut trigger_clear_selection = false;
    let mut trigger_forget_selected = false;
    let mut trigger_backup_selected = false;
    let mut trigger_delete_selected_confirm = false;
    let mut trigger_edit_sha: Option<String> = None;
    let mut trigger_batch_edit = false;
    let mut trigger_clear_draft_sha: Option<String> = None;
    let mut trigger_export_gpx_sha: Option<String> = None;
    let mut trigger_copy_path: Option<String> = None;
    let mut trigger_open_folder: Option<std::path::PathBuf> = None;

    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;

        // Attached Toolbar directly above the Table
        let any_selected_unsynced = app
            .selected_rides
            .iter()
            .any(|sha| app.is_ride_unsynced(sha));
        let any_selected_synced = app
            .selected_rides
            .iter()
            .any(|sha| app.ledger.is_synced(sha) || app.ledger.is_strava_synced(sha));

        Toolbar::new().attached().show(ui, |bar| {
            let search_resp = bar.add(
                Input::search(&mut app.search_query)
                    .placeholder("Filter activities… (/)")
                    .small()
                    .width(156.0),
            );
            if app.focus_search_requested {
                search_resp.request_focus();
                app.focus_search_requested = false;
            }
            bar.separator();
            for &filter in ActivityStatusFilter::ALL {
                let count = match filter {
                    ActivityStatusFilter::All => total_visible_source,
                    ActivityStatusFilter::New => new_count,
                    ActivityStatusFilter::Synced => synced_count,
                    ActivityStatusFilter::Failed => failed_count,
                };
                if filter == ActivityStatusFilter::Failed && failed_count == 0
                    && app.status_filter != ActivityStatusFilter::Failed
                {
                    continue;
                }
                let text = if filter == ActivityStatusFilter::All || count == 0 {
                    filter.label().to_owned()
                } else {
                    format!("{} ({count})", filter.label())
                };
                let btn = if app.status_filter == filter {
                    Button::primary(text).xsmall()
                } else {
                    Button::new(text).xsmall()
                };
                if bar.button(btn).clicked() {
                    app.status_filter = filter;
                }
            }

            bar.right(|bar| {
                if selected_count > 0 {
                    if selected_count == 1
                        && let Some(sha) = app.selected_rides.iter().next().cloned()
                        && bar
                            .button(
                                Button::new("Edit")
                                    .icon(ui_icon(Icon::Pencil))
                                    .small()
                                    .disabled(is_busy)
                                    .tooltip("Edit title, description, sport type, and equipment before syncing"),
                            )
                            .clicked()
                    {
                        trigger_edit_sha = Some(sha);
                    } else if selected_count > 1
                        && bar
                            .button(
                                Button::new(format!("Batch Edit ({selected_count})"))
                                    .icon(ui_icon(Icon::Pencil))
                                    .small()
                                    .disabled(is_busy)
                                    .tooltip("Edit activity type, equipment, flags, or title template for all selected activities"),
                            )
                            .clicked()
                    {
                        trigger_batch_edit = true;
                    }
                    if any_selected_unsynced
                        && bar
                            .button(
                                Button::new("Mark Synced")
                                    .icon(ui_icon(Icon::Check))
                                    .small()
                                    .disabled(is_busy)
                                    .tooltip(
                                        "Mark selected activities as already synced locally without uploading",
                                    ),
                            )
                            .clicked()
                    {
                        trigger_mark_selected_synced = true;
                    }
                    if !any_selected_unsynced
                        && any_selected_synced
                        && bar
                            .button(
                                Button::new("Mark Unsynced")
                                    .icon(ui_icon(Icon::CircleX))
                                    .small()
                                    .disabled(is_busy),
                            )
                            .clicked()
                    {
                        trigger_forget_selected = true;
                    }
                    if bar
                        .button(
                            Button::primary(format!("Sync ({selected_count})"))
                                .icon(ui_icon(Icon::Upload))
                                .small()
                                .disabled(is_busy || !can_sync),
                        )
                        .clicked()
                    {
                        trigger_sync_selected = true;
                    }
                    if !in_archive
                        && bar
                            .button(
                                Button::icon_only(ui_icon(Icon::Trash2))
                                    .small()
                                    .disabled(is_busy)
                                    .tooltip(format!(
                                        "Back up locally and delete {selected_count} selected activity/activities from device…"
                                    )),
                            )
                            .clicked()
                    {
                        trigger_delete_selected_confirm = true;
                    }
                    if bar
                        .button(
                            Button::icon_only(ui_icon(Icon::X))
                                .small()
                                .disabled(is_busy)
                                .tooltip(format!("Clear selection ({selected_count})")),
                        )
                        .clicked()
                    {
                        trigger_clear_selection = true;
                    }
                } else if !in_archive {
                    if unsynced_count > 0 {
                        if app.settings.sync_garmin_enabled
                            && bar
                                .button(
                                    Button::new("Reconcile")
                                        .icon(ui_icon(Icon::CircleCheck))
                                        .small()
                                        .disabled(is_busy || !can_reconcile)
                                        .tooltip(if can_reconcile {
                                            "Check Garmin Connect and mark activities that are already uploaded"
                                        } else {
                                            "Sign in to Garmin Connect to reconcile existing activities"
                                        }),
                                )
                                .clicked()
                        {
                            trigger_reconcile = true;
                        }
                        if bar
                            .button(
                                Button::new("Mark All Synced")
                                    .icon(ui_icon(Icon::Check))
                                    .small()
                                    .disabled(is_busy)
                                    .tooltip(
                                        "Mark all unsynced activities currently on the device as already synced",
                                    ),
                            )
                            .clicked()
                        {
                            trigger_mark_all_confirm = true;
                        }
                        if bar
                            .button(Button::new("Select New").small().disabled(is_busy))
                            .clicked()
                        {
                            trigger_select_unsynced = true;
                        }
                    }

                    let sync_btn = Badge::new().count(unsynced_count).show(bar.ui(), |ui| {
                        ui.add(
                            Button::primary("Sync New")
                                .icon(ui_icon(Icon::Upload))
                                .small()
                                .disabled(is_busy || unsynced_count == 0 || !can_sync)
                                .tooltip(if !can_sync {
                                    "Sign in to Garmin Connect or connect Strava in Settings first"
                                } else if unsynced_count == 0 {
                                    "All activities on device are already synced"
                                } else {
                                    "Upload all unsynced activities to enabled destinations"
                                }),
                        )
                    });
                    if sync_btn.clicked() {
                        trigger_sync_unsynced = true;
                    }
                }

                bar.separator();
                if bar
                    .button(
                        Button::icon_only(ui_icon(Icon::RefreshCw))
                            .small()
                            .disabled(is_busy)
                            .tooltip(if in_archive {
                                "Rescan local backup archive (Ctrl+R)"
                            } else {
                                "Refresh activities from device (Ctrl+R)"
                            }),
                    )
                    .clicked()
                {
                    trigger_refresh = true;
                }
            });
        });

        let columns = [
            Column::new("status", "Status").width(116.0),
            Column::new("date", "Date").width(150.0),
            Column::new("type", "").width(34.0).resizable(false),
            Column::new("file", "Activity / File").width(180.0).fill(),
            Column::new("distance", "Distance").width(96.0),
            Column::new("duration", "Duration").width(96.0),
            Column::new("speed", "Avg Speed")
                .width(96.0)
                .hide_below(620.0),
            Column::new("ascent", "Ascent")
                .width(84.0)
                .hide_below(740.0),
            Column::new("hr", "Avg HR").width(76.0).hide_below(840.0),
        ];

        let imperial = app.settings.imperial_units;
        let mut clicked_row_sha: Option<String> = None;
        let mut double_clicked_row_sha: Option<String> = None;

        struct RidesDelegate<'a> {
            app: &'a EdgeSyncApp,
            indices: &'a [usize],
            imperial: bool,
            clicked_sha: &'a mut Option<String>,
            double_clicked_sha: &'a mut Option<String>,
        }

        impl TableDelegate for RidesDelegate<'_> {
            fn row_count(&self) -> usize {
                self.indices.len()
            }

            fn is_selected(&self, row: usize) -> bool {
                self.indices
                    .get(row)
                    .and_then(|&idx| self.app.active_activities().get(idx))
                    .is_some_and(|r| self.app.selected_rides.contains(&r.sha256))
            }

            fn row_response(&mut self, row: usize, response: &egui::Response) {
                if let Some(ride) = self
                    .indices
                    .get(row)
                    .and_then(|&idx| self.app.active_activities().get(idx))
                {
                    if response.double_clicked() {
                        *self.double_clicked_sha = Some(ride.sha256.clone());
                    } else if response.clicked() {
                        *self.clicked_sha = Some(ride.sha256.clone());
                    }
                }
            }

            fn cell(&mut self, ui: &mut egui::Ui, cell: &TableCell<'_>) {
                let Some(&idx) = self.indices.get(cell.row) else {
                    return;
                };
                let Some(ride) = self.app.active_activities().get(idx) else {
                    return;
                };

                match cell.column {
                    0 => match self.app.ride_status(&ride.sha256) {
                        RideUploadStatus::Uploading => {
                            ui.horizontal(|ui| {
                                ui.add(Progress::new().small());
                                ui.add(Label::new("Uploading").font(TextRole::Caption));
                            });
                        }
                        RideUploadStatus::Synced(SyncSource::Uploaded) => {
                            let tip = match (
                                self.app.ledger.is_synced(&ride.sha256),
                                self.app.ledger.is_strava_synced(&ride.sha256),
                            ) {
                                (true, true) => "Uploaded to Garmin Connect and Strava",
                                (true, false) => "Uploaded to Garmin Connect by EdgeSync",
                                (false, true) => "Uploaded directly to Strava by EdgeSync",
                                (false, false) => "Synced",
                            };
                            ui.add(Tag::success("Synced").small()).on_hover_text(tip);
                        }
                        RideUploadStatus::Synced(SyncSource::Reconciled) => {
                            ui.add(Tag::info("On Garmin").small())
                                .on_hover_text("Matched with an existing Garmin Connect activity");
                        }
                        RideUploadStatus::Synced(SyncSource::Duplicate) => {
                            ui.add(Tag::info("Duplicate").small())
                                .on_hover_text("Already existed remotely (duplicate)");
                        }
                        RideUploadStatus::Synced(SyncSource::Manual) => {
                            ui.add(Tag::new("Marked Synced").small())
                                .on_hover_text("Marked as already synced locally");
                        }
                        RideUploadStatus::Partial { garmin, strava } => {
                            let (label, tip) = if garmin && !strava {
                                (
                                    "Garmin Only",
                                    "Synced to Garmin Connect — not yet uploaded to Strava",
                                )
                            } else {
                                (
                                    "Strava Only",
                                    "Synced to Strava — not yet uploaded to Garmin Connect",
                                )
                            };
                            ui.add(Tag::info(label).small()).on_hover_text(tip);
                        }
                        RideUploadStatus::Failed(err) => {
                            ui.add(Tag::danger("Failed").small()).on_hover_text(err);
                        }
                        RideUploadStatus::New => {
                            ui.add(Tag::warning("New").small());
                        }
                    },
                    1 => {
                        cell.label(ui, fit::format_date(ride.started_at));
                    }
                    2 => {
                        let colors = &tokens(ui.ctx()).colors;
                        let (icon_kind, tint) =
                            if let Some(draft) = self.app.ledger.get_draft(&ride.sha256) {
                                (
                                    ActivityIcon::for_activity(
                                        Some(draft.sport_type.as_str()),
                                        &ride.sport,
                                        draft.trainer,
                                        draft.commute,
                                    ),
                                    colors.primary.background,
                                )
                            } else {
                                (
                                    ActivityIcon::for_activity(None, &ride.sport, false, false),
                                    colors.muted_foreground,
                                )
                            };
                        ui.centered_and_justified(|ui| {
                            ui.add(
                                activity_icon(icon_kind)
                                    .fit_to_exact_size(egui::Vec2::splat(16.0))
                                    .tint(tint),
                            )
                            .on_hover_text(icon_kind.label());
                        });
                    }
                    3 => {
                        let backed_up = self.app.ledger.is_backed_up(&ride.sha256);
                        let backup_note = if backed_up {
                            "\nLocal backup: Verified in archive"
                        } else {
                            "\nLocal backup: Not archived yet"
                        };
                        if let Some(draft) = self.app.ledger.get_draft(&ride.sha256) {
                            let icon_kind = ActivityIcon::for_activity(
                                Some(draft.sport_type.as_str()),
                                &ride.sport,
                                draft.trainer,
                                draft.commute,
                            );
                            let display = if !draft.title.trim().is_empty() {
                                draft.title.as_str()
                            } else {
                                ride.filename.as_str()
                            };
                            let mut tip =
                                format!("File: {}\nType: {}", ride.filename, icon_kind.label());
                            if !draft.description.trim().is_empty() {
                                tip.push_str(&format!("\nNotes: {}", draft.description.trim()));
                            }
                            tip.push_str(backup_note);
                            tip.push_str("\nDouble-click to edit details");
                            cell.label(ui, display).on_hover_text(tip);
                        } else {
                            let icon_kind =
                                ActivityIcon::for_activity(None, &ride.sport, false, false);
                            let tip = format!(
                                "Type: {}\nDouble-click to edit activity title, notes, and equipment before syncing{backup_note}",
                                icon_kind.label()
                            );
                            cell.label(ui, &ride.filename).on_hover_text(tip);
                        }
                    }
                    4 => {
                        cell.label(ui, fit::format_distance(ride.distance_m, self.imperial));
                    }
                    5 => {
                        cell.label(ui, fit::format_duration(ride.duration_secs));
                    }
                    6 => {
                        cell.label(ui, fit::format_speed(ride.avg_speed_mps, self.imperial));
                    }
                    7 => {
                        cell.label(ui, fit::format_ascent(ride.ascent_m, self.imperial));
                    }
                    8 => {
                        let hr = ride
                            .avg_hr_bpm
                            .map(|bpm| format!("{bpm} bpm"))
                            .unwrap_or_else(|| "—".to_owned());
                        cell.label(ui, &hr);
                    }
                    _ => {}
                }
            }

            fn empty_state(&mut self, ui: &mut egui::Ui) -> bool {
                let (icon, title, desc) = if self.app.activity_source == ActivityViewSource::Archive
                    && self.app.archive_activities.is_empty()
                {
                    (
                        Icon::Folder,
                        "Local backup archive is empty",
                        "Connect your Garmin Edge to automatically archive .fit activities locally.",
                    )
                } else {
                    (
                        Icon::Filter,
                        "No matching activities",
                        "Adjust the filter or switch status chips to see other activities.",
                    )
                };
                paint_table_empty_state(ui, icon, title, desc);
                true
            }
        }

        struct RidesTableStyle;

        impl TableStyle for RidesTableStyle {
            fn paint_row(&self, row: &TableRowConfiguration<'_>) {
                let theme = row.theme;
                let accent = theme.primary.background;
                let fill = if row.state.selected {
                    let alpha = if row.state.hovered { 0.28 } else { 0.21 };
                    accent.gamma_multiply(alpha)
                } else if row.state.hovered {
                    theme.table.hover.gamma_multiply(0.55)
                } else if row.state.striped {
                    theme.table.even
                } else {
                    egui::Color32::TRANSPARENT
                };
                row.paint_fill(fill);
                row.paint_divider(theme.table.row_border);
                if row.state.selected {
                    let bar = egui::Rect::from_min_size(
                        row.rect.min,
                        egui::vec2(3.0, row.rect.height()),
                    );
                    row.painter()
                        .rect_filled(bar, egui::CornerRadius::ZERO, accent);
                }
            }

            fn paint_header(&self, header: &TableHeaderConfiguration<'_>) {
                header.paint_title(None);
            }
        }

        let available_h = (ui.available_height() - 4.0).max(200.0);
        let table_loading = in_archive && app.archive_loading;
        let mut table_state = std::mem::take(&mut app.table_state);
        let table_resp = {
            let mut delegate = RidesDelegate {
                app,
                indices: &filtered_indices,
                imperial,
                clicked_sha: &mut clicked_row_sha,
                double_clicked_sha: &mut double_clicked_row_sha,
            };
            Table::new(&mut table_state, &columns)
                .style(&RidesTableStyle)
                .attached_top(true)
                .app_selection(true)
                .multi_select(true)
                .loading(table_loading)
                .max_height(available_h)
                .scrollbar_mode(ScrollbarMode::Always)
                .show(ui, &mut delegate)
        };
        app.table_state = table_state;

        let ride_menu_id = egui::Id::unique("edgesync-ride-context-menu");
        if let Some(row) = table_resp.secondary_clicked
            && let Some(ride) = filtered_indices
                .get(row)
                .and_then(|&idx| app.active_activities().get(idx))
        {
            let sha = ride.sha256.clone();
            if !app.selected_rides.contains(&sha) {
                app.selected_rides.clear();
                app.selected_rides.insert(sha.clone());
            }
            app.context_menu_ride_sha = Some(sha);
            let pos = ui
                .ctx()
                .input(|i| i.pointer.interact_pos())
                .unwrap_or_else(|| table_resp.response.rect.center());
            Menu::open_at(ui.ctx(), ride_menu_id, pos);
        }

        if egui::Popup::is_id_open(ui.ctx(), ride_menu_id) {
            if let Some(target_sha) = app.context_menu_ride_sha.clone()
                && let Some(ride) = app.find_activity(&target_sha).cloned()
            {
                let sel_count = app.selected_rides.len().max(1);
                let multi = sel_count > 1 && app.selected_rides.contains(&ride.sha256);
                let any_selected_unsynced = app
                    .selected_rides
                    .iter()
                    .any(|sha| app.is_ride_unsynced(sha));
                let any_selected_synced = app
                    .selected_rides
                    .iter()
                    .any(|sha| app.ledger.is_synced(sha) || app.ledger.is_strava_synced(sha));
                let has_draft = app.ledger.get_draft(&ride.sha256).is_some();
                let garmin_url = app
                    .ledger
                    .get(&ride.sha256)
                    .and_then(|e| e.activity_id.as_deref())
                    .map(|id| format!("https://connect.garmin.com/modern/activity/{id}"));
                let strava_url = app
                    .ledger
                    .get_strava(&ride.sha256)
                    .and_then(|e| e.activity_id.as_deref())
                    .map(|id| format!("https://www.strava.com/activities/{id}"));

                let header_title = if multi {
                    format!("{sel_count} activities selected")
                } else {
                    app.ledger
                        .get_draft(&ride.sha256)
                        .filter(|d| !d.title.trim().is_empty())
                        .map(|d| d.title.clone())
                        .unwrap_or_else(|| ride.filename.clone())
                };
                let header_aside = (!multi).then(|| {
                    format!(
                        "{} · {}",
                        fit::format_date(ride.started_at),
                        fit::format_distance(ride.distance_m, imperial)
                    )
                });

                Menu::new()
                    .id(ride_menu_id)
                    .min_width(220.0)
                    .show_context(&table_resp.response, |menu| {
                        menu.header(header_title, header_aside.as_deref());
                        menu.separator();

                        if multi {
                            if menu
                                .add(
                                    MenuItem::new(format!("Batch Edit {sel_count} Selected…"))
                                        .icon(ui_icon(Icon::Pencil))
                                        .disabled(is_busy),
                                )
                                .clicked()
                            {
                                trigger_batch_edit = true;
                            }
                        } else if menu
                            .add(
                                MenuItem::new("Edit Details…")
                                    .icon(ui_icon(Icon::Pencil))
                                    .disabled(is_busy),
                            )
                            .clicked()
                        {
                            trigger_edit_sha = Some(ride.sha256.clone());
                        }

                        let sync_label = if multi {
                            format!("Sync Selected ({sel_count})")
                        } else {
                            "Sync Activity".to_owned()
                        };
                        if menu
                            .add(
                                MenuItem::new(sync_label)
                                    .icon(ui_icon(Icon::Upload))
                                    .disabled(is_busy || !can_sync),
                            )
                            .clicked()
                        {
                            trigger_sync_selected = true;
                        }

                        menu.separator();

                        let mark_synced_label = if multi {
                            format!("Mark Selected as Synced ({sel_count})")
                        } else {
                            "Mark as Synced".to_owned()
                        };
                        if menu
                            .add(
                                MenuItem::new(mark_synced_label)
                                    .icon(ui_icon(Icon::Check))
                                    .disabled(is_busy || !any_selected_unsynced),
                            )
                            .clicked()
                        {
                            trigger_mark_selected_synced = true;
                        }

                        let mark_unsynced_label = if multi {
                            format!("Mark Selected as Unsynced ({sel_count})")
                        } else {
                            "Mark as Unsynced".to_owned()
                        };
                        if menu
                            .add(
                                MenuItem::new(mark_unsynced_label)
                                    .icon(ui_icon(Icon::CircleX))
                                    .disabled(is_busy || !any_selected_synced),
                            )
                            .clicked()
                        {
                            trigger_forget_selected = true;
                        }

                        if has_draft
                            && menu
                                .add(
                                    MenuItem::new("Clear Draft Details")
                                        .icon(ui_icon(Icon::Trash2))
                                        .destructive()
                                        .disabled(is_busy),
                                )
                                .clicked()
                        {
                            trigger_clear_draft_sha = Some(ride.sha256.clone());
                        }

                        if garmin_url.is_some() || strava_url.is_some() {
                            menu.separator();
                            if let Some(url) = &garmin_url {
                                menu.link("Open on Garmin Connect", url);
                            }
                            if let Some(url) = &strava_url {
                                menu.link("Open on Strava", url);
                            }
                        }

                        menu.separator();

                        if !multi
                            && menu
                                .add(
                                    MenuItem::new("Export as GPX…")
                                        .icon(ui_icon(Icon::Download))
                                        .disabled(app.gpx_export_in_progress),
                                )
                                .clicked()
                        {
                            trigger_export_gpx_sha = Some(ride.sha256.clone());
                        }
                        if menu
                            .add(MenuItem::new("Copy File Path").icon(ui_icon(Icon::Copy)))
                            .clicked()
                        {
                            trigger_copy_path = Some(ride.path.to_string_lossy().into_owned());
                        }
                        if menu
                            .add(MenuItem::new("Open Containing Folder").icon(ui_icon(Icon::Folder)))
                            .clicked()
                        {
                            trigger_open_folder = Some(ride.path.clone());
                        }

                        if !in_archive {
                            menu.separator();

                            let any_selected_unbacked = app
                                .selected_rides
                                .iter()
                                .any(|sha| !app.ledger.is_backed_up(sha));
                            let backup_label = if multi {
                                format!("Back Up Selected Locally ({sel_count})")
                            } else if app.ledger.is_backed_up(&ride.sha256) {
                                "Backed Up Locally (Re-verify)".to_owned()
                            } else {
                                "Back Up Locally".to_owned()
                            };
                            if menu
                                .add(
                                    MenuItem::new(backup_label)
                                        .icon(ui_icon(if any_selected_unbacked {
                                            Icon::Download
                                        } else {
                                            Icon::CircleCheck
                                        }))
                                        .disabled(is_busy),
                                )
                                .clicked()
                            {
                                trigger_backup_selected = true;
                            }

                            let delete_label = if multi {
                                format!("Delete Selected from Device… ({sel_count})")
                            } else {
                                "Delete from Device…".to_owned()
                            };
                            if menu
                                .add(
                                    MenuItem::new(delete_label)
                                        .icon(ui_icon(Icon::Trash2))
                                        .destructive()
                                        .disabled(is_busy),
                                )
                                .clicked()
                            {
                                trigger_delete_selected_confirm = true;
                            }
                        }

                        if multi {
                            menu.separator();
                            if menu
                                .add(MenuItem::new("Clear Selection").icon(ui_icon(Icon::X)))
                                .clicked()
                            {
                                trigger_clear_selection = true;
                            }
                        }
                    });
            }
        } else {
            app.context_menu_ride_sha = None;
        }

        if let Some(sha) = double_clicked_row_sha {
            app.selected_rides.insert(sha.clone());
            trigger_edit_sha = Some(sha);
        } else if let Some(sha) = clicked_row_sha
            && !app.selected_rides.remove(&sha)
        {
            app.selected_rides.insert(sha);
        }
    });

    if let Some(sha) = trigger_edit_sha {
        app.open_ride_editor(&sha);
    }
    if trigger_batch_edit {
        app.open_batch_editor();
    }
    if let Some(sha) = trigger_clear_draft_sha {
        app.clear_ride_draft(&sha);
    }
    if let Some(sha) = trigger_export_gpx_sha {
        app.export_activity_gpx(&sha);
    }
    if let Some(path_str) = trigger_copy_path {
        ui.ctx().copy_text(path_str);
    }
    if let Some(path) = trigger_open_folder {
        app.open_containing_folder(&path);
    }

    if trigger_sync_unsynced {
        app.sync_unsynced_rides();
    }
    if trigger_sync_selected {
        app.sync_selected_rides();
    }
    if trigger_reconcile {
        app.reconcile_with_garmin();
    }
    if trigger_mark_selected_synced {
        app.mark_selected_as_synced();
    }
    if trigger_mark_all_confirm {
        app.show_mark_all_confirm = true;
    }
    if trigger_select_unsynced {
        app.select_all_unsynced();
    }
    if trigger_clear_selection {
        app.selected_rides.clear();
    }
    if trigger_forget_selected {
        app.forget_selected_from_ledger();
    }
    if trigger_backup_selected {
        app.backup_selected_activities();
    }
    if trigger_delete_selected_confirm {
        app.show_delete_activities_confirm = true;
    }
    if trigger_refresh {
        if in_archive {
            app.refresh_archive_now();
        } else {
            app.poll_device_now();
        }
    }

    if app.show_mark_all_confirm {
        let mut open = app.show_mark_all_confirm;
        let resp = AlertDialog::new("mark-all-synced-confirm")
            .title("Mark all activities as already synced?")
            .description(format!(
                "This marks all {unsynced_count} unsynced activity/activities currently on your \
                 device as synced in EdgeSync's local ledger without uploading them to Garmin \
                 Connect. You can always select activities later and click Mark Unsynced."
            ))
            .confirm()
            .ok_text("Mark All Synced")
            .centered()
            .show(ui.ctx(), &mut open);
        app.show_mark_all_confirm = open;
        if resp.action == Some(AlertDialogAction::Ok) {
            app.mark_all_unsynced_as_synced();
        }
    }
}

/// Renders the pre-sync Activity Metadata Editor as a right-hand sliding `fastframe-ui` `Sheet`.
pub fn show_editor_dialog(app: &mut EdgeSyncApp, ctx: &egui::Context) {
    let Some(sha) = app.editing_ride_sha.clone() else {
        return;
    };

    let imperial = app.settings.imperial_units;
    let activity = app.find_activity(&sha).cloned();

    let mut open = true;
    let mut trigger_save = false;
    let mut trigger_clear = false;
    let mut trigger_cancel = false;
    let mut trigger_export_gpx = false;
    let mut trigger_reload_garmin_gear = false;
    let mut trigger_reload_strava_gear = false;

    let garmin_signed_in = matches!(app.auth_state, AuthState::SignedIn { .. });
    let strava_connected = matches!(app.strava_state, StravaAuthState::Connected { .. });
    let garmin_gear = app.garmin_gear.clone();
    let default_garmin_gear_id = app.settings.default_garmin_gear_id.clone();
    let strava_bikes = app.strava_bikes.clone();
    let has_custom = app.editing_metadata.has_custom_values();
    let gpx_export_busy = app.gpx_export_in_progress;
    let can_export_gpx = !gpx_export_busy
        && app
            .inspected_telemetry
            .as_ref()
            .is_none_or(fit::ActivityTelemetry::has_gps);

    Sheet::new("ride-metadata-editor")
        .placement(SheetPlacement::Right)
        .size(500.0)
        .title("Edit Activity Details")
        .footer(|ui| {
            if ui
                .add(Button::primary("Save Details").icon(ui_icon(Icon::Check)).small())
                .clicked()
            {
                trigger_save = true;
            }
            if ui.add(Button::new("Cancel").small()).clicked() {
                trigger_cancel = true;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if has_custom
                    && ui
                        .add(Button::new("Clear Draft").icon(ui_icon(Icon::Trash2)).small())
                        .clicked()
                {
                    trigger_clear = true;
                }
                if ui
                    .add(
                        Button::new("Export GPX")
                            .icon(ui_icon(Icon::Download))
                            .small()
                            .loading(gpx_export_busy)
                            .disabled(!can_export_gpx)
                            .tooltip(if can_export_gpx {
                                "Export full-resolution GPS track as GPX 1.1"
                            } else {
                                "No GPS trackpoints found in this activity"
                            }),
                    )
                    .clicked()
                {
                    trigger_export_gpx = true;
                }
            });
        })
        .show(ctx, &mut open, |ui| {
            let theme = tokens(ui.ctx());
            let colors = &theme.colors;
            let muted = colors.muted_foreground;
            let field_w = ui.available_width();

            // Uneditable activity metrics in a 3-row Bento grid (zero-lag inside scrolling Sheet):
            // Row 1 (full width): Date / Time
            // Row 2 (3 cols, large bold KPI font): Distance | Moving Time | Elevation
            // Row 3 (4 cols, compact): Avg Speed | Max Speed | Elapsed | Avg HR
            if let Some(ride) = &activity {
                let gap = 6.0;
                let row_gap = 5.0;
                let card_fill = colors.secondary.background.gamma_multiply(0.45);
                let card_stroke = egui::Stroke::new(1.0, colors.border);

                // Row 1: Date / Time + filename (single compact full-width row)
                paint_grid_card(ui, field_w, 30.0, card_fill, card_stroke, |ui| {
                    ui.horizontal(|ui| {
                        ui.add(Icon::Calendar.size(12.0).color(muted));
                        ui.add(
                            Label::new(fit::format_date_long(ride.started_at))
                                .font(TextRole::Caption),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(ride.filename.as_str())
                                        .font(egui::FontId::monospace(11.5))
                                        .color(muted),
                                )
                                .truncate(),
                            );
                        });
                    });
                });

                ui.add_space(row_gap);

                // Row 2: 3 equal KPI cards (bold 18.5 pt numerals)
                let col3_w = ((field_w - gap * 2.0) / 3.0).floor().max(80.0);
                let col3_last_w = (field_w - col3_w * 2.0 - gap * 2.0).max(80.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    paint_grid_card(ui, col3_w, 50.0, card_fill, card_stroke, |ui| {
                        paint_metric_tile(
                            ui,
                            "Distance",
                            &fit::format_distance(ride.distance_m, imperial),
                            18.5,
                            true,
                            colors.foreground,
                            muted,
                        );
                    });
                    paint_grid_card(ui, col3_w, 50.0, card_fill, card_stroke, |ui| {
                        paint_metric_tile(
                            ui,
                            "Moving Time",
                            &fit::format_duration(ride.duration_secs),
                            18.5,
                            true,
                            colors.foreground,
                            muted,
                        );
                    });
                    paint_grid_card(ui, col3_last_w, 50.0, card_fill, card_stroke, |ui| {
                        paint_metric_tile(
                            ui,
                            "Elevation",
                            &fit::format_ascent(ride.ascent_m, imperial),
                            18.5,
                            true,
                            colors.foreground,
                            muted,
                        );
                    });
                });

                ui.add_space(row_gap);

                // Row 3: 4 equal compact metric cards
                let col4_w = ((field_w - gap * 3.0) / 4.0).floor().max(64.0);
                let col4_last_w = (field_w - col4_w * 3.0 - gap * 3.0).max(64.0);
                let hr = ride
                    .avg_hr_bpm
                    .map(|bpm| format!("{bpm} bpm"))
                    .unwrap_or_else(|| "—".to_owned());
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    paint_grid_card(ui, col4_w, 40.0, card_fill, card_stroke, |ui| {
                        paint_metric_tile(
                            ui,
                            "Avg Speed",
                            &fit::format_speed(ride.avg_speed_mps, imperial),
                            13.0,
                            false,
                            colors.foreground,
                            muted,
                        );
                    });
                    paint_grid_card(ui, col4_w, 40.0, card_fill, card_stroke, |ui| {
                        paint_metric_tile(
                            ui,
                            "Max Speed",
                            &fit::format_speed(ride.max_speed_mps, imperial),
                            13.0,
                            false,
                            colors.foreground,
                            muted,
                        );
                    });
                    paint_grid_card(ui, col4_w, 40.0, card_fill, card_stroke, |ui| {
                        paint_metric_tile(
                            ui,
                            "Elapsed",
                            &fit::format_duration(ride.elapsed_secs),
                            13.0,
                            false,
                            colors.foreground,
                            muted,
                        );
                    });
                    paint_grid_card(ui, col4_last_w, 40.0, card_fill, card_stroke, |ui| {
                        paint_metric_tile(
                            ui,
                            "Avg HR",
                            &hr,
                            13.0,
                            false,
                            colors.foreground,
                            muted,
                        );
                    });
                });

                ui.add_space(8.0);
            }

            // Segmented Tabs: Details | Analysis (custom accented sliding active segment)
            let mut tab_idx = usize::from(app.edit_sheet_tab == EditSheetTab::Analysis);
            TabBar::new("edit-sheet-tabs", &mut tab_idx)
                .style(&AccentSegmentedTabs)
                .small()
                .fill()
                .tab(Tab::new("Details").icon(ui_icon(Icon::Pencil)))
                .tab(Tab::new("Analysis").icon(stat_icon(StatIcon::Elevation)))
                .show(ui);
            app.edit_sheet_tab = if tab_idx == 1 {
                EditSheetTab::Analysis
            } else {
                EditSheetTab::Details
            };
            ui.add_space(8.0);

            if app.edit_sheet_tab == EditSheetTab::Analysis {
                crate::ui::analysis::show(app, ui, &sha, field_w);
                return;
            }

            ui.horizontal(|ui| {
                ui.add(Label::new("Activity Title").font(TextRole::Caption));
                let active_kind = ActivityIcon::from_code(&app.editing_metadata.sport_type)
                    .unwrap_or(ActivityIcon::RoadCycling);
                let tpl = app
                    .settings
                    .per_sport_defaults
                    .get(active_kind.code())
                    .and_then(|r| r.title_template.as_deref())
                    .filter(|t| !t.trim().is_empty())
                    .or_else(|| {
                        let global = app.settings.default_title_template.trim();
                        (!global.is_empty()).then_some(global)
                    })
                    .unwrap_or("{time_of_day} {sport}");
                let suggested = workflows::render_title_template(
                    tpl,
                    activity.as_ref().and_then(|a| a.started_at),
                    activity.as_ref().and_then(|a| a.distance_m),
                    active_kind,
                    imperial,
                );
                if !suggested.is_empty() {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add(
                                Button::new("Use Template")
                                    .xsmall()
                                    .tooltip(format!("Fill title with \"{suggested}\"")),
                            )
                            .clicked()
                        {
                            app.editing_metadata.title = suggested;
                        }
                    });
                }
            });
            ui.add_space(2.0);
            ui.add(
                Input::new(&mut app.editing_metadata.title)
                    .placeholder("e.g. Morning Valley Loop")
                    .width(field_w),
            );

            ui.add_space(6.0);
            ui.add(Label::new("Description / Notes").font(TextRole::Caption));
            ui.add_space(2.0);
            ui.add(
                Textarea::new(&mut app.editing_metadata.description)
                    .rows(2)
                    .placeholder("Route notes, weather, training effort…")
                    .width(field_w),
            );

            ui.add_space(6.0);
            let mut selected_activity = ActivityIcon::from_code(&app.editing_metadata.sport_type)
                .unwrap_or(ActivityIcon::RoadCycling);
            ui.horizontal(|ui| {
                ui.add(Label::new("Activity Type").font(TextRole::Caption));
                if selected_activity.code() != selected_activity.strava_sport_type() {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add(
                            Label::new(format!("Strava: {}", selected_activity.strava_sport_type()))
                                .font(TextRole::Caption)
                                .color(muted),
                        );
                    });
                }
            });
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let preview_side = 32.0;
                let (icon_rect, icon_resp) =
                    ui.allocate_exact_size(egui::Vec2::splat(preview_side), egui::Sense::hover());
                ui.painter().rect(
                    icon_rect,
                    egui::CornerRadius::same(6),
                    colors.secondary.background.gamma_multiply(0.5),
                    egui::Stroke::new(1.0, colors.border),
                    egui::StrokeKind::Inside,
                );
                let glyph_rect =
                    egui::Rect::from_center_size(icon_rect.center(), egui::Vec2::splat(18.0));
                activity_icon(selected_activity)
                    .tint(colors.primary.background)
                    .paint_at(ui, glyph_rect);
                icon_resp.on_hover_text(selected_activity.label());

                let mut activity_picker =
                    Picker::new("edit-activity-type-picker", &mut selected_activity)
                        .searchable(true)
                        .highlight_matches(true)
                        .search_placeholder("Search activity types…")
                        .placeholder("Select activity type…")
                        .empty_text("No matching activity types")
                        .width((field_w - preview_side - 6.0).max(160.0))
                        .menu_max_height(280.0);
                for &category in ActivityCategory::ALL {
                    let options: Vec<PickerOption<'_, ActivityIcon>> = ActivityIcon::ALL
                        .iter()
                        .copied()
                        .filter(|icon| icon.category() == category)
                        .map(|kind| {
                            PickerOption::new(kind, kind.label()).icon(activity_icon(kind))
                        })
                        .collect();
                    activity_picker = activity_picker.group(category.label(), options);
                }
                if ui.add(activity_picker).changed() {
                    workflows::apply_sport_defaults_to_draft(
                        &mut app.editing_metadata,
                        &app.settings,
                        selected_activity,
                    );
                }
            });

            ui.add_space(8.0);
            ui.add(Separator::horizontal());
            ui.add_space(6.0);

            // Garmin Connect Equipment searchable dropdown
            ui.horizontal(|ui| {
                ui.add(Label::new("Garmin Connect Equipment").font(TextRole::Caption));
                if garmin_signed_in {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add(
                                Button::icon_only(ui_icon(Icon::RefreshCw))
                                    .xsmall()
                                    .disabled(app.garmin_gear_loading)
                                    .tooltip("Reload Garmin Connect equipment"),
                            )
                            .clicked()
                        {
                            trigger_reload_garmin_gear = true;
                        }
                    });
                }
            });
            ui.add_space(2.0);
            if garmin_gear.is_empty() {
                let msg = if garmin_signed_in {
                    if app.garmin_gear_loading {
                        "Loading Garmin equipment…"
                    } else {
                        "No active gear found on Garmin Connect."
                    }
                } else {
                    "Sign in to Garmin Connect to choose equipment."
                };
                ui.add(Label::new(msg).font(TextRole::Caption).color(muted));
            } else {
                let selected_garmin_id = app.editing_metadata.garmin_gear_id.clone();
                let mut picker = Picker::new(
                    "edit-garmin-gear-picker",
                    &mut app.editing_metadata.garmin_gear_id,
                )
                .searchable(true)
                .highlight_matches(true)
                .cleanable(true)
                .search_placeholder("Search Garmin equipment…")
                .placeholder("None")
                .empty_text("No matching equipment")
                .width(field_w)
                .menu_max_height(240.0)
                .entry(PickerOption::new(None, "None"));
                for item in garmin_gear.iter().filter(|g| {
                    !g.is_retired() || selected_garmin_id.as_deref() == Some(g.id.as_str())
                }) {
                    let label = if item.is_retired() {
                        format!("{} (Retired)", item.name)
                    } else {
                        item.name.clone()
                    };
                    let mut opt = PickerOption::new(Some(item.id.clone()), label);
                    if default_garmin_gear_id.as_deref() == Some(item.id.as_str()) {
                        opt = opt.icon(ui_icon(Icon::Star));
                    }
                    picker = picker.entry(opt);
                }
                ui.add(picker);
            }

            ui.add_space(6.0);

            // Strava Equipment searchable dropdown
            ui.horizontal(|ui| {
                ui.add(Label::new("Strava Equipment").font(TextRole::Caption));
                if strava_connected {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add(
                                Button::icon_only(ui_icon(Icon::RefreshCw))
                                    .xsmall()
                                    .disabled(app.strava_busy)
                                    .tooltip("Refresh Strava equipment"),
                            )
                            .clicked()
                        {
                            trigger_reload_strava_gear = true;
                        }
                    });
                }
            });
            ui.add_space(2.0);
            if strava_bikes.is_empty() {
                let msg = if strava_connected {
                    "No equipment found on your Strava profile."
                } else {
                    "Connect Strava in Settings to pick Strava equipment."
                };
                ui.add(Label::new(msg).font(TextRole::Caption).color(muted));
            } else {
                let mut picker = Picker::new(
                    "edit-strava-gear-picker",
                    &mut app.editing_metadata.strava_gear_id,
                )
                .searchable(true)
                .highlight_matches(true)
                .cleanable(true)
                .search_placeholder("Search Strava equipment…")
                .placeholder("None")
                .empty_text("No matching equipment")
                .width(field_w)
                .menu_max_height(240.0)
                .entry(PickerOption::new(None, "None"));
                for bike in &strava_bikes {
                    let mut opt = PickerOption::new(Some(bike.id.clone()), bike.name.clone());
                    if bike.primary {
                        opt = opt.icon(ui_icon(Icon::Star));
                    }
                    picker = picker.entry(opt);
                }
                ui.add(picker);
            }

            ui.add_space(8.0);
            ui.add(Separator::horizontal());
            ui.add_space(6.0);

            ui.horizontal(|ui| {
                ui.add(Toggle::new(&mut app.editing_metadata.commute, "Commute").small());
                ui.add_space(12.0);
                ui.add(Toggle::new(&mut app.editing_metadata.trainer, "Indoor Trainer").small());
            });

            ui.add_space(4.0);
            ui.add(
                Label::new(
                    "Details are saved locally and applied when syncing to Garmin Connect and/or Strava.",
                )
                .font(TextRole::Caption)
                .color(muted),
            );
        });

    if trigger_reload_garmin_gear {
        app.refresh_garmin_gear();
    }
    if trigger_reload_strava_gear {
        app.refresh_strava_gear();
    }
    if trigger_export_gpx {
        app.export_activity_gpx(&sha);
    }
    if trigger_clear {
        app.clear_ride_editor_draft();
    }
    if trigger_save {
        app.save_ride_editor();
    } else if trigger_cancel || !open {
        app.close_ride_editor();
    }
}

struct AccentSegmentedTabs;

impl TabBarStyle for AccentSegmentedTabs {
    fn metrics(&self, size: Size) -> TabMetrics {
        tab_bar_styles::Segmented.metrics(size)
    }

    fn paint_bar(&self, ui: &egui::Ui, bar: &TabBarConfiguration<'_>) {
        tab_bar_styles::Segmented.paint_bar(ui, bar);
    }

    fn slides(&self) -> bool {
        true
    }

    fn paint_indicator(&self, ui: &egui::Ui, bar: &TabBarConfiguration<'_>, rect: egui::Rect) {
        let theme = tokens(ui.ctx());
        let accent = theme.colors.primary.background;
        let radius = (theme.shape.radius - 1.0).max(4.0);
        bar.strip_painter().rect(
            rect,
            egui::CornerRadius::from(radius),
            accent.gamma_multiply(0.28),
            egui::Stroke::new(1.0, accent.gamma_multiply(0.70)),
            egui::StrokeKind::Inside,
        );
    }

    fn paint(&self, ui: &egui::Ui, tab: &TabConfiguration<'_>) {
        let theme = tokens(ui.ctx());
        let color = if tab.state.selected {
            theme.colors.primary.background
        } else if tab.state.hovered {
            theme.colors.foreground
        } else {
            theme.colors.muted_foreground
        };
        tab.paint_content(ui, &theme, color);
        tab.paint_focus_ring(&theme, tab.rect, (theme.shape.radius - 1.0).max(4.0));
    }
}

pub(super) fn paint_grid_card(
    ui: &mut egui::Ui,
    width: f32,
    height: f32,
    fill: egui::Color32,
    stroke: egui::Stroke,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    let (rect, _resp) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    ui.painter().rect(
        rect,
        egui::CornerRadius::same(8),
        fill,
        stroke,
        egui::StrokeKind::Inside,
    );
    let inner = rect.shrink2(egui::vec2(8.0, 5.0));
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.set_clip_rect(rect.intersect(ui.clip_rect()));
    add_contents(&mut child);
}

pub(super) fn paint_metric_tile(
    ui: &mut egui::Ui,
    label: &str,
    value: &str,
    value_size: f32,
    bold: bool,
    fg: egui::Color32,
    muted: egui::Color32,
) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        ui.add(
            Label::new(label)
                .font(TextRole::Caption)
                .color(muted)
                .max_lines(1),
        );
        if bold {
            let family = ui.fonts_mut(|fonts| {
                let families = fonts.families();
                for name in ["inter-bold", "inter-semibold"] {
                    let cand = egui::FontFamily::Name(name.into());
                    if families.contains(&cand) {
                        return cand;
                    }
                }
                egui::FontFamily::Proportional
            });
            ui.add(
                egui::Label::new(
                    egui::RichText::new(value)
                        .font(egui::FontId::new(value_size, family))
                        .color(fg),
                )
                .truncate(),
            );
        } else {
            ui.add(
                Label::new(value)
                    .font(TextRole::Title)
                    .text_size(value_size)
                    .max_lines(1),
            );
        }
    });
}

/// Renders the safe device cleanup dialogs (Delete Selected from Device & Free Up Space / Prune).
pub fn show_cleanup_dialogs(app: &mut EdgeSyncApp, ctx: &egui::Context) {
    // 1. Delete Selected Activities from Device confirmation
    if app.show_delete_activities_confirm {
        let selected: Vec<_> = app
            .activities
            .iter()
            .filter(|r| app.selected_rides.contains(&r.sha256))
            .collect();
        if selected.is_empty() {
            app.show_delete_activities_confirm = false;
        } else {
            let count = selected.len();
            let total_bytes: u64 = selected.iter().map(|r| r.size_bytes).sum();
            let unsynced_sel = selected
                .iter()
                .filter(|r| !app.is_activity_synced(&r.sha256))
                .count();
            let unbacked_sel = selected
                .iter()
                .filter(|r| !app.ledger.is_backed_up(&r.sha256))
                .count();
            let archive_dir = app.effective_backup_dir();

            let mut desc = format!(
                "Remove {count} activity file(s) ({}) from your Garmin Edge?\n\n\
                 Safety guarantee: EdgeSync will verify a SHA-256-checked copy exists in {} \
                 before deleting any file from the device.",
                device::format_bytes(total_bytes),
                archive_dir.display()
            );
            if unsynced_sel > 0 {
                desc.push_str(&format!(
                    "\n\nWarning: {unsynced_sel} of the selected activity/activities have not \
                     been synced to your enabled destination(s) yet."
                ));
            }

            let ok_label = if unbacked_sel > 0 {
                "Back Up & Delete"
            } else {
                "Delete from Device"
            };

            let mut open = app.show_delete_activities_confirm;
            let resp = AlertDialog::new("delete-selected-activities-confirm")
                .icon(ui_icon(Icon::Trash2))
                .title(format!("Delete {count} activity/activities from device?"))
                .description(desc)
                .confirm()
                .destructive()
                .ok_text(ok_label)
                .cancel_text("Cancel")
                .centered()
                .show(ctx, &mut open);

            match resp.action {
                Some(AlertDialogAction::Ok) => {
                    app.show_delete_activities_confirm = false;
                    app.delete_selected_from_device();
                }
                Some(AlertDialogAction::Cancel) => {
                    app.show_delete_activities_confirm = false;
                }
                None => {
                    app.show_delete_activities_confirm = open;
                }
            }
        }
    }

    // 2. Free Up Space / Prune Synced Activities modal
    if !app.show_prune_dialog {
        return;
    }

    let muted = tokens(ctx).colors.muted_foreground;
    let archive_dir = app.effective_backup_dir();
    let candidates: Vec<(String, u64)> = app
        .prune_candidates()
        .into_iter()
        .map(|r| (r.sha256.clone(), r.size_bytes))
        .collect();
    let candidate_count = candidates.len();
    let candidate_bytes: u64 = candidates.iter().map(|(_, sz)| *sz).sum();
    let unsynced_kept = app.unsynced_count();
    let is_busy = app.delete_in_progress || app.sync_progress.is_some();

    let mut open = app.show_prune_dialog;
    let mut trigger_prune = false;
    let mut trigger_cancel = false;
    let mut settings_changed = false;

    Dialog::new("prune-synced-dialog")
        .title("Free Up Device Storage")
        .width(500.0)
        .footer(|ui| {
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let btn_label = if candidate_count == 0 {
                        "Nothing to Prune".to_owned()
                    } else {
                        format!(
                            "Back Up & Prune {candidate_count} ({})",
                            device::format_bytes(candidate_bytes)
                        )
                    };
                    if ui
                        .add(
                            Button::destructive(btn_label)
                                .icon(ui_icon(Icon::Trash2))
                                .disabled(is_busy || candidate_count == 0),
                        )
                        .clicked()
                    {
                        trigger_prune = true;
                    }
                    if ui.add(Button::new("Cancel")).clicked() {
                        trigger_cancel = true;
                    }
                });
            });
        })
        .show(ctx, &mut open, |ui| {
            ui.add(
                Label::new(
                    "Remove already-synced .fit activities from your Garmin Edge while keeping verified local backups.",
                )
                .font(TextRole::Caption)
                .color(muted),
            );
            ui.add_space(10.0);
            ui.add(Label::new("Select synced activities to remove from device").font(TextRole::Caption));
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                let by_age = !app.prune_mode_all_synced;
                let age_btn = if by_age {
                    Button::primary("Older than threshold").small()
                } else {
                    Button::new("Older than threshold").small()
                };
                if ui.add(age_btn).clicked() {
                    app.prune_mode_all_synced = false;
                }

                let all_btn = if app.prune_mode_all_synced {
                    Button::primary("All synced activities").small()
                } else {
                    Button::new("All synced activities").small()
                };
                if ui.add(all_btn).clicked() {
                    app.prune_mode_all_synced = true;
                }
            });

            if !app.prune_mode_all_synced {
                ui.add_space(10.0);
                ui.add(Label::new("Keep recent synced activities within:").font(TextRole::Caption));
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    for days in [7u32, 14, 30, 60, 90] {
                        let sel = app.settings.prune_older_than_days == days;
                        let label = format!("{days} days");
                        let btn = if sel {
                            Button::primary(label).small()
                        } else {
                            Button::new(label).small()
                        };
                        if ui.add(btn).clicked() {
                            app.settings.prune_older_than_days = days;
                            settings_changed = true;
                        }
                    }
                });
            }

            ui.add_space(12.0);
            ui.add(Separator::horizontal());
            ui.add_space(10.0);

            if candidate_count == 0 {
                ui.add(
                    Label::new("No synced activities on the connected device match this filter.")
                        .color(muted),
                );
            } else {
                ui.add(Label::new(format!(
                    "{candidate_count} synced activity file(s) ({}) will be removed from the device.",
                    device::format_bytes(candidate_bytes)
                )));
            }
            if unsynced_kept > 0 {
                ui.add_space(4.0);
                ui.add(
                    Label::new(format!(
                        "{unsynced_kept} unsynced activity/activities will remain untouched on the device."
                    ))
                    .font(TextRole::Caption)
                    .color(muted),
                );
            }

            ui.add_space(8.0);
            ui.add(
                Label::new(format!(
                    "Safety guarantee: every file is backed up and SHA-256 verified in {} before removal.",
                    archive_dir.display()
                ))
                .font(TextRole::Caption)
                .color(muted),
            );
        });

    if settings_changed {
        app.save_settings();
    }
    if trigger_prune {
        app.show_prune_dialog = false;
        app.prune_synced_from_device();
    } else if trigger_cancel || !open {
        app.show_prune_dialog = false;
    }
}

/// Renders the right-hand Batch Edit Activities sheet for updating multiple selected
/// activities' type, equipment, flags, or templated titles in one step.
pub fn show_batch_edit_dialog(app: &mut EdgeSyncApp, ctx: &egui::Context) {
    if !app.show_batch_edit {
        return;
    }
    let count = app.selected_rides.len();
    if count < 2 {
        app.show_batch_edit = false;
        return;
    }

    let mut open = true;
    let mut trigger_apply = false;
    let mut trigger_cancel = false;

    let garmin_gear = app.garmin_gear.clone();
    let default_garmin_gear_id = app.settings.default_garmin_gear_id.clone();
    let strava_bikes = app.strava_bikes.clone();
    let imperial = app.settings.imperial_units;
    let has_any_change = app.batch_edit.has_any_change();
    let sample_activity = app
        .selected_rides
        .iter()
        .next()
        .and_then(|sha| app.find_activity(sha))
        .cloned();

    Sheet::new("batch-metadata-editor")
        .placement(SheetPlacement::Right)
        .size(448.0)
        .title(format!("Batch Edit ({count} Activities)"))
        .footer(|ui| {
            if ui
                .add(
                    Button::primary(format!("Apply to {count} Activities"))
                        .icon(ui_icon(Icon::Check))
                        .disabled(!has_any_change),
                )
                .clicked()
            {
                trigger_apply = true;
            }
            if ui.add(Button::new("Cancel")).clicked() {
                trigger_cancel = true;
            }
        })
        .show(ctx, &mut open, |ui| {
            let theme = tokens(ui.ctx());
            let colors = &theme.colors;
            let muted = colors.muted_foreground;
            let field_w = ui.available_width();

            ui.add(
                Label::new("Enable only the fields you want to overwrite across all selected activities. Unchecked fields keep each activity's existing values.")
                    .font(TextRole::Caption)
                    .color(muted),
            );

            ui.add_space(10.0);
            ui.add(Separator::horizontal());
            ui.add_space(8.0);

            // 1. Activity Type
            ui.add(Toggle::new(&mut app.batch_edit.set_sport_type, "Set Activity Type").small());
            if app.batch_edit.set_sport_type {
                ui.add_space(4.0);
                let mut selected_kind = ActivityIcon::from_code(&app.batch_edit.sport_type)
                    .unwrap_or(ActivityIcon::RoadCycling);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let preview_side = 32.0;
                    let (icon_rect, _) = ui
                        .allocate_exact_size(egui::Vec2::splat(preview_side), egui::Sense::hover());
                    ui.painter().rect(
                        icon_rect,
                        egui::CornerRadius::same(6),
                        colors.secondary.background.gamma_multiply(0.5),
                        egui::Stroke::new(1.0, colors.border),
                        egui::StrokeKind::Inside,
                    );
                    let glyph_rect =
                        egui::Rect::from_center_size(icon_rect.center(), egui::Vec2::splat(18.0));
                    activity_icon(selected_kind)
                        .tint(colors.primary.background)
                        .paint_at(ui, glyph_rect);

                    let mut picker = Picker::new("batch-activity-type-picker", &mut selected_kind)
                        .searchable(true)
                        .highlight_matches(true)
                        .search_placeholder("Search activity types…")
                        .width((field_w - preview_side - 6.0).max(160.0))
                        .menu_max_height(260.0);
                    for &category in ActivityCategory::ALL {
                        let options: Vec<PickerOption<'_, ActivityIcon>> = ActivityIcon::ALL
                            .iter()
                            .copied()
                            .filter(|icon| icon.category() == category)
                            .map(|kind| {
                                PickerOption::new(kind, kind.label()).icon(activity_icon(kind))
                            })
                            .collect();
                        picker = picker.group(category.label(), options);
                    }
                    if ui.add(picker).changed() {
                        app.batch_edit.sport_type = selected_kind.code().to_owned();
                    }
                });
                ui.add_space(4.0);
                ui.add(
                    Toggle::new(
                        &mut app.batch_edit.apply_sport_defaults,
                        "Also apply this sport's default equipment & flags",
                    )
                    .small(),
                );
            }

            ui.add_space(8.0);
            ui.add(Separator::horizontal());
            ui.add_space(8.0);

            // 2. Garmin Equipment
            ui.add(
                Toggle::new(
                    &mut app.batch_edit.set_garmin_gear,
                    "Set Garmin Connect Equipment",
                )
                .small(),
            );
            if app.batch_edit.set_garmin_gear {
                ui.add_space(4.0);
                if garmin_gear.is_empty() {
                    ui.add(
                        Label::new("No Garmin Connect gear loaded yet.")
                            .font(TextRole::Caption)
                            .color(muted),
                    );
                } else {
                    let mut picker = Picker::new(
                        "batch-garmin-gear-picker",
                        &mut app.batch_edit.garmin_gear_id,
                    )
                    .searchable(true)
                    .highlight_matches(true)
                    .cleanable(true)
                    .search_placeholder("Search Garmin equipment…")
                    .placeholder("None")
                    .width(field_w)
                    .menu_max_height(220.0)
                    .entry(PickerOption::new(None, "None"));
                    for item in garmin_gear.iter().filter(|g| !g.is_retired()) {
                        let mut opt = PickerOption::new(Some(item.id.clone()), item.name.clone());
                        if default_garmin_gear_id.as_deref() == Some(item.id.as_str()) {
                            opt = opt.icon(ui_icon(Icon::Star));
                        }
                        picker = picker.entry(opt);
                    }
                    ui.add(picker);
                }
            }

            ui.add_space(8.0);

            // 3. Strava Equipment
            ui.add(
                Toggle::new(&mut app.batch_edit.set_strava_gear, "Set Strava Equipment").small(),
            );
            if app.batch_edit.set_strava_gear {
                ui.add_space(4.0);
                if strava_bikes.is_empty() {
                    ui.add(
                        Label::new("No Strava equipment loaded yet.")
                            .font(TextRole::Caption)
                            .color(muted),
                    );
                } else {
                    let mut picker = Picker::new(
                        "batch-strava-gear-picker",
                        &mut app.batch_edit.strava_gear_id,
                    )
                    .searchable(true)
                    .highlight_matches(true)
                    .cleanable(true)
                    .search_placeholder("Search Strava equipment…")
                    .placeholder("None")
                    .width(field_w)
                    .menu_max_height(220.0)
                    .entry(PickerOption::new(None, "None"));
                    for bike in &strava_bikes {
                        let mut opt = PickerOption::new(Some(bike.id.clone()), bike.name.clone());
                        if bike.primary {
                            opt = opt.icon(ui_icon(Icon::Star));
                        }
                        picker = picker.entry(opt);
                    }
                    ui.add(picker);
                }
            }

            ui.add_space(8.0);
            ui.add(Separator::horizontal());
            ui.add_space(8.0);

            // 4. Title Template
            ui.add(
                Toggle::new(
                    &mut app.batch_edit.set_title_template,
                    "Generate Titles from Template",
                )
                .small(),
            );
            if app.batch_edit.set_title_template {
                ui.add_space(4.0);
                ui.add(
                    Input::new(&mut app.batch_edit.title_template)
                        .placeholder("{time_of_day} {sport}")
                        .width(field_w),
                );
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
                    for &(tpl, _) in TITLE_TEMPLATE_PRESETS {
                        if ui.add(Button::new(tpl).xsmall()).clicked() {
                            app.batch_edit.title_template = tpl.to_owned();
                        }
                    }
                });
                let preview_kind = if app.batch_edit.set_sport_type {
                    ActivityIcon::from_code(&app.batch_edit.sport_type)
                        .unwrap_or(ActivityIcon::RoadCycling)
                } else {
                    ActivityIcon::RoadCycling
                };
                let preview = workflows::render_title_template(
                    &app.batch_edit.title_template,
                    sample_activity.as_ref().and_then(|a| a.started_at),
                    sample_activity.as_ref().and_then(|a| a.distance_m),
                    preview_kind,
                    imperial,
                );
                if !preview.is_empty() {
                    ui.add_space(2.0);
                    ui.add(
                        Label::new(format!("Preview: {preview}"))
                            .font(TextRole::Caption)
                            .color(muted),
                    );
                }
            }

            ui.add_space(8.0);
            ui.add(Separator::horizontal());
            ui.add_space(8.0);

            // 5. Commute & Trainer flags
            ui.horizontal(|ui| {
                ui.add(Toggle::new(&mut app.batch_edit.set_commute, "Set Commute").small());
                if app.batch_edit.set_commute {
                    ui.add_space(8.0);
                    let label = if app.batch_edit.commute { "On" } else { "Off" };
                    ui.add(Toggle::new(&mut app.batch_edit.commute, label).small());
                }
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.add(Toggle::new(&mut app.batch_edit.set_trainer, "Set Indoor Trainer").small());
                if app.batch_edit.set_trainer {
                    ui.add_space(8.0);
                    let label = if app.batch_edit.trainer { "On" } else { "Off" };
                    ui.add(Toggle::new(&mut app.batch_edit.trainer, label).small());
                }
            });
        });

    if trigger_apply {
        app.apply_batch_editor();
    } else if trigger_cancel || !open {
        app.show_batch_edit = false;
    }
}
