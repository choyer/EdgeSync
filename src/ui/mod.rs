//! Top-level EdgeSync sidebar + content + status bar layout built on `fastframe-ui`.

pub mod account;
pub mod analysis;
mod courses;
#[cfg(test)]
mod demo_route;
pub mod device_card;
pub mod device_illustrations;
pub mod gear;
pub mod rides;
pub mod settings;

use fastframe_ui::{
    Alert, AlertDialog, AlertDialogAction, Avatar, Button, ButtonGroup, ButtonRole, Dialog, Icon,
    Label, Separator, Sidebar, SidebarCollapsible, SidebarMenuItem, Size, StatusBar, TextRole,
    button_styles, tokens,
};

use crate::app::{
    ActiveTab, ActivityViewSource, AuthState, BannerKind, EdgeSyncApp, GearPlatform,
    StravaAuthState,
};
use crate::device::{DeviceState, MountTarget};
use crate::icon::ui_icon;
use crate::workflows::ActivityStatusFilter;

const SIDEBAR_WIDTH: f32 = 276.0;

/// Draws the full EdgeSync window UI (full-width bottom status bar, left sidebar with
/// hardware telemetry card, and main content workspace).
pub fn draw(app: &mut EdgeSyncApp, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();

    // Global & view-scoped keyboard shortcuts (guarded against typing & open modals)
    handle_keyboard_shortcuts(app, &ctx);

    // 1. Full-width bottom status bar
    draw_status_bar(app, ui);

    // 2. Left navigation & hardware telemetry sidebar
    let mut action_sync = false;
    let mut action_reconcile = false;
    let mut action_backup = false;
    let mut action_prune = false;
    let mut action_send_courses = false;
    let mut action_refresh = false;
    let mut action_sign_in = false;
    let mut action_mount: Option<MountTarget> = None;

    egui::Panel::left("edgesync-sidebar-panel")
        .exact_size(SIDEBAR_WIDTH)
        .resizable(false)
        .frame(egui::Frame::NONE)
        .show(ui, |ui| {
            let unsynced = app.unsynced_count();
            let queued_courses = app.queued_courses_count();
            let has_activities = !app.activities.is_empty();
            let is_signed_in = matches!(app.auth_state, AuthState::SignedIn { .. });
            let sync_garmin_enabled = app.settings.sync_garmin_enabled;
            let can_sync = app.has_ready_sync_destination();
            let can_reconcile = sync_garmin_enabled && is_signed_in;
            let is_busy = app.sync_progress.is_some()
                || app.reconcile_in_progress
                || app.backup_in_progress
                || app.delete_in_progress
                || app.course_transfer_in_progress;
            let device_state = app.device_state.clone();
            let auth_state = app.auth_state.clone();
            let garmin_profile = app.garmin_profile.clone();
            let garmin_avatar = app.garmin_avatar_image(&ctx);
            let active_tab = app.active_tab;
            let last_non_settings_tab = app.last_non_settings_tab;

            Sidebar::new("edgesync-sidebar")
                .width(SIDEBAR_WIDTH)
                .collapsible(SidebarCollapsible::None)
                .show(ui, |sidebar| {
                    // Top of sidebar: Head-on Garmin Edge illustration & live device info card
                    sidebar.header(|sidebar| {
                        device_card::show_sidebar_device(app, sidebar.ui());
                    });

                    // Middle of sidebar: Navigation + Contextual Device Actions
                    sidebar.content(|sidebar| {
                        sidebar.group("Navigation", |sidebar| {
                            if sidebar_nav_item(
                                sidebar.ui(),
                                "Activities",
                                Icon::Clock,
                                active_tab == ActiveTab::Rides,
                                (unsynced > 0).then_some(unsynced),
                            )
                            .clicked()
                            {
                                app.navigate_to(ActiveTab::Rides);
                            }

                            if sidebar_nav_item(
                                sidebar.ui(),
                                "Courses",
                                Icon::Pin,
                                active_tab == ActiveTab::Courses,
                                (queued_courses > 0).then_some(queued_courses),
                            )
                            .clicked()
                            {
                                app.navigate_to(ActiveTab::Courses);
                            }

                            if sidebar_nav_item(
                                sidebar.ui(),
                                "Gear",
                                Icon::Star,
                                active_tab == ActiveTab::Gear,
                                None,
                            )
                            .clicked()
                            {
                                app.navigate_to(ActiveTab::Gear);
                            }
                        });

                        sidebar.group("Device Actions", |sidebar| match &device_state {
                            DeviceState::Connected(_) => {
                                if sidebar
                                    .item(
                                        SidebarMenuItem::new("Sync New Activities")
                                            .icon(ui_icon(Icon::Upload))
                                            .disabled(is_busy || unsynced == 0 || !can_sync),
                                    )
                                    .clicked()
                                {
                                    action_sync = true;
                                }
                                if sidebar
                                    .item(
                                        SidebarMenuItem::new("Reconcile with Garmin")
                                            .icon(ui_icon(Icon::CircleCheck))
                                            .disabled(is_busy || unsynced == 0 || !can_reconcile),
                                    )
                                    .clicked()
                                {
                                    action_reconcile = true;
                                }
                                if sidebar
                                    .item(
                                        SidebarMenuItem::new("Back Up Locally")
                                            .icon(ui_icon(Icon::Download))
                                            .disabled(is_busy || !has_activities),
                                    )
                                    .clicked()
                                {
                                    action_backup = true;
                                }
                                if sidebar
                                    .item(
                                        SidebarMenuItem::new("Free Up Space…")
                                            .icon(ui_icon(Icon::Trash2))
                                            .disabled(is_busy || !has_activities),
                                    )
                                    .clicked()
                                {
                                    action_prune = true;
                                }
                                if sidebar
                                    .item(
                                        SidebarMenuItem::new("Send Courses…")
                                            .icon(ui_icon(Icon::Plus))
                                            .disabled(is_busy || app.course_picker_open),
                                    )
                                    .clicked()
                                {
                                    action_send_courses = true;
                                }
                                if sidebar
                                    .item(
                                        SidebarMenuItem::new("Refresh")
                                            .icon(ui_icon(Icon::RefreshCw))
                                            .disabled(is_busy),
                                    )
                                    .clicked()
                                {
                                    action_refresh = true;
                                }
                            }
                            DeviceState::Unmounted { target, .. } => {
                                if sidebar
                                    .item(
                                        SidebarMenuItem::new("Mount Device")
                                            .icon(ui_icon(Icon::Folder))
                                            .disabled(app.mount_in_progress),
                                    )
                                    .clicked()
                                {
                                    action_mount = Some(target.clone());
                                }
                                if sidebar
                                    .item(
                                        SidebarMenuItem::new("Rescan USB")
                                            .icon(ui_icon(Icon::RefreshCw)),
                                    )
                                    .clicked()
                                {
                                    action_refresh = true;
                                }
                            }
                            DeviceState::Disconnected => {
                                if sidebar
                                    .item(
                                        SidebarMenuItem::new("Scan for Device")
                                            .icon(ui_icon(Icon::Search)),
                                    )
                                    .clicked()
                                {
                                    action_refresh = true;
                                }
                            }
                        });
                    });

                    // Bottom of sidebar: Garmin Connect Avatar & profile footer + Settings toggle
                    sidebar.footer(|sidebar| {
                        let theme = tokens(sidebar.ui().ctx());
                        let colors = &theme.colors;
                        let settings_active = active_tab == ActiveTab::Settings;
                        let mut toggle_settings = false;
                        sidebar.ui().horizontal(|ui| match &auth_state {
                            AuthState::SignedIn { display_name } => {
                                let mut avatar =
                                    Avatar::new().name(display_name.as_str()).size(Size::Medium);
                                if let Some(img) = garmin_avatar.clone() {
                                    avatar = avatar.image(img);
                                }
                                ui.add(avatar);

                                let mut tip_lines = vec![display_name.clone()];
                                if let Some(prof) = &garmin_profile {
                                    if let Some(u) = &prof.username {
                                        tip_lines.push(format!("@{u}"));
                                    }
                                    if let Some(loc) = &prof.location {
                                        tip_lines.push(loc.clone());
                                    }
                                }
                                if !sync_garmin_enabled {
                                    tip_lines.push("Garmin sync disabled".to_owned());
                                } else if tip_lines.len() == 1 {
                                    tip_lines.push("Garmin Connect".to_owned());
                                }
                                let tip = tip_lines.join("\n");

                                // Reserve space on the right for the Settings button.
                                let text_w = (ui.available_width() - 34.0).max(80.0);
                                ui.allocate_ui_with_layout(
                                    egui::vec2(text_w, 34.0),
                                    egui::Layout::top_down(egui::Align::Min),
                                    |ui| {
                                        ui.spacing_mut().item_spacing.y = 1.0;
                                        ui.add(
                                            Label::new(display_name.as_str())
                                                .font(TextRole::Body)
                                                .max_lines(1),
                                        )
                                        .on_hover_text(tip.as_str());
                                        if !sync_garmin_enabled {
                                            ui.add(
                                                Label::new("Garmin sync disabled")
                                                    .font(TextRole::Caption)
                                                    .color(colors.warning.background)
                                                    .max_lines(1),
                                            )
                                            .on_hover_text(tip.as_str());
                                        } else {
                                            show_profile_meta_row(
                                                ui,
                                                garmin_profile.as_ref(),
                                                "Garmin Connect",
                                                true,
                                                Some(tip.as_str()),
                                            );
                                        }
                                    },
                                );

                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if sidebar_settings_button(
                                            ui,
                                            settings_active,
                                            last_non_settings_tab,
                                        )
                                        .clicked()
                                        {
                                            toggle_settings = true;
                                        }
                                    },
                                );
                            }
                            AuthState::Checking | AuthState::SigningIn => {
                                ui.add(Avatar::new().size(Size::Medium));
                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 1.0;
                                    ui.add(Label::new("Garmin Connect").font(TextRole::Caption));
                                    ui.add(
                                        Label::new("Connecting…")
                                            .font(TextRole::Caption)
                                            .color(colors.muted_foreground),
                                    );
                                });
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if sidebar_settings_button(
                                            ui,
                                            settings_active,
                                            last_non_settings_tab,
                                        )
                                        .clicked()
                                        {
                                            toggle_settings = true;
                                        }
                                    },
                                );
                            }
                            AuthState::SignedOut => {
                                ui.add(Avatar::new().size(Size::Medium));
                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 1.0;
                                    ui.add(Label::new("Signed out").font(TextRole::Caption));
                                    ui.add(
                                        Label::new("Garmin Connect")
                                            .font(TextRole::Caption)
                                            .color(colors.muted_foreground),
                                    );
                                });
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if sidebar_settings_button(
                                            ui,
                                            settings_active,
                                            last_non_settings_tab,
                                        )
                                        .clicked()
                                        {
                                            toggle_settings = true;
                                        }
                                        if ui
                                            .add(
                                                Button::primary("Sign In")
                                                    .icon(ui_icon(Icon::Lock))
                                                    .small(),
                                            )
                                            .clicked()
                                        {
                                            action_sign_in = true;
                                        }
                                    },
                                );
                            }
                        });
                        if toggle_settings {
                            app.toggle_settings();
                        }
                    });
                });
        });

    // Apply sidebar actions
    if action_sync {
        app.sync_unsynced_rides();
    }
    if action_reconcile {
        app.reconcile_with_garmin();
    }
    if action_backup {
        app.backup_all_on_device();
    }
    if action_prune {
        app.show_prune_dialog = true;
    }
    if action_send_courses {
        app.navigate_to(ActiveTab::Courses);
        app.pick_course_files();
    }
    if action_refresh {
        app.poll_device_now();
    }
    if action_sign_in {
        app.open_login_dialog();
    }
    if let Some(target) = action_mount {
        app.mount_detected_device(target);
    }

    // 3. Main right-hand workspace pane
    egui::CentralPanel::default()
        .frame(egui::Frame::central_panel(ui.style()).inner_margin(egui::Margin::symmetric(20, 16)))
        .show(ui, |ui| {
            let muted = tokens(ui.ctx()).colors.muted_foreground;

            // Workspace header
            ui.horizontal(|ui| {
                let (title, subtitle) = match app.active_tab {
                    ActiveTab::Rides => (
                        "Activities",
                        if app.activity_source == ActivityViewSource::Archive {
                            format!(
                                "Local backup archive ({})",
                                app.effective_backup_dir().display()
                            )
                        } else {
                            match &app.device_state {
                                DeviceState::Connected(dev) => {
                                    format!("Activities stored on {}", dev.display_title())
                                }
                                DeviceState::Unmounted { model, .. } => {
                                    format!("{model} detected — mount to browse activities")
                                }
                                DeviceState::Disconnected => {
                                    "Connect your Garmin Edge to view and sync .fit activities"
                                        .to_owned()
                                }
                            }
                        },
                    ),
                    ActiveTab::Courses => (
                        "Courses",
                        match &app.device_state {
                            DeviceState::Connected(dev) => format!(
                                "Send .gpx/.tcx/.fit routes to {} (Garmin/NewFiles/)",
                                dev.display_title()
                            ),
                            DeviceState::Unmounted { model, .. } => {
                                format!("{model} detected — mount to manage courses")
                            }
                            DeviceState::Disconnected => {
                                "Connect your Garmin Edge to send or manage route courses".to_owned()
                            }
                        },
                    ),
                    ActiveTab::Gear => (
                        "Gear",
                        "Manage equipment and choose default gear for syncing".to_owned(),
                    ),
                    ActiveTab::Settings => (
                        "Settings",
                        "Sync destinations, local backup archive, Garmin Connect, Strava API v3, and Omarchy themes"
                            .to_owned(),
                    ),
                };

                ui.vertical(|ui| {
                    ui.add(Label::new(title).font(TextRole::Title));
                    ui.add(Label::new(subtitle).font(TextRole::Caption).color(muted));
                });

                if app.active_tab == ActiveTab::Rides {
                    let theme = tokens(ui.ctx());
                    let colors = &theme.colors;
                    let controls = theme.shape.controls;
                    let btn_size = Size::Large;
                    let btn_h = controls.heights[btn_size];
                    let btn_pad = controls.paddings[btn_size] * 2.0;
                    let btn_font = egui::FontId::new(
                        controls.text_sizes[btn_size],
                        egui::FontFamily::Name("inter-semibold".into()),
                    );
                    let device_connected = matches!(app.device_state, DeviceState::Connected(_));
                    let in_archive = app.activity_source == ActivityViewSource::Archive;
                    let dev_label = if device_connected {
                        "Device"
                    } else {
                        "Device (Offline)"
                    };
                    let dev_w = (ui
                        .painter()
                        .layout_no_wrap(dev_label.to_owned(), btn_font.clone(), colors.foreground)
                        .size()
                        .x
                        + btn_pad)
                        .ceil()
                        .max(btn_h);
                    let arch_w = (ui
                        .painter()
                        .layout_no_wrap("Local Archive".to_owned(), btn_font, colors.foreground)
                        .size()
                        .x
                        + btn_pad)
                        .ceil()
                        .max(btn_h);
                    let group_w = dev_w + arch_w;

                    let device_btn = if !in_archive {
                        Button::primary(dev_label)
                    } else {
                        Button::new(dev_label).style(&button_styles::Outline)
                    }
                    .tooltip("Show activities on connected Garmin Edge");
                    let archive_btn = if in_archive {
                        Button::primary("Local Archive")
                    } else {
                        Button::new("Local Archive").style(&button_styles::Outline)
                    }
                    .tooltip("Browse backed-up .fit activities locally");

                    let mut switch_source: Option<ActivityViewSource> = None;
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.allocate_ui_with_layout(
                            egui::vec2(group_w, btn_h),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                let mut sel = vec![usize::from(in_archive)];
                                let group = ButtonGroup::new()
                                    .size(btn_size)
                                    .button(device_btn)
                                    .button(archive_btn)
                                    .selection(&mut sel)
                                    .show(ui);
                                if group.response.changed()
                                    && let Some(&idx) = sel.first()
                                {
                                    switch_source = Some(if idx == 1 {
                                        ActivityViewSource::Archive
                                    } else {
                                        ActivityViewSource::Device
                                    });
                                }
                            },
                        );
                    });
                    if let Some(src) = switch_source {
                        app.set_activity_source(src);
                    }
                }
            });

            ui.add_space(10.0);
            ui.add(Separator::horizontal());
            ui.add_space(12.0);

            // Dismissible feedback banner with bold title next to icon + succinct details + X close icon
            if let Some(banner) = app.banner.clone() {
                let alert = match banner.kind {
                    BannerKind::Info => Alert::info(banner.message.as_str()),
                    BannerKind::Success => Alert::success(banner.message.as_str()),
                    BannerKind::Warning => Alert::warning(banner.message.as_str()),
                    BannerKind::Error => Alert::error(banner.message.as_str()),
                }
                .title(banner.title.as_str())
                .closable();
                if alert.show(ui).closed {
                    app.banner = None;
                }
                ui.add_space(10.0);
            }

            // Active page content
            match app.active_tab {
                ActiveTab::Rides => rides::show(app, ui),
                ActiveTab::Courses => courses::show(app, ui),
                ActiveTab::Gear => gear::show(app, ui),
                ActiveTab::Settings => settings::show(app, ui),
            }
        });

    // Global drag-and-drop handler + translucent drop overlay for course files
    handle_course_drag_and_drop(app, &ctx);

    // Modal dialogs (Sign In, MFA, Ride Metadata Editor, Batch Editor, Device Cleanup, Course Delete, Gear, Garmin Alert, Shortcuts)
    account::show_dialogs(app, &ctx);
    rides::show_editor_dialog(app, &ctx);
    rides::show_batch_edit_dialog(app, &ctx);
    rides::show_cleanup_dialogs(app, &ctx);
    courses::show_delete_course_dialog(app, &ctx);
    gear::show_dialogs(app, &ctx);
    show_garmin_disabled_startup_dialog(app, &ctx);
    show_shortcuts_dialog(app, &ctx);

    // Theme transition overlay (Omarchy slanted band reveal)
    app.themes.paint_transition(&ctx);
}

fn handle_course_drag_and_drop(app: &mut EdgeSyncApp, ctx: &egui::Context) {
    let (hovering, dropped_paths): (bool, Vec<std::path::PathBuf>) = ctx.input(|i| {
        let hovering = !i.raw.hovered_files.is_empty();
        let dropped = i
            .raw
            .dropped_files
            .iter()
            .map(|f| f.path().to_path_buf())
            .collect();
        (hovering, dropped)
    });

    if hovering {
        let theme = tokens(ctx);
        let colors = &theme.colors;
        let connected = matches!(app.device_state, DeviceState::Connected(_));
        let screen = ctx.content_rect();
        egui::Area::new(egui::Id::unique("edgesync-drop-overlay"))
            .order(egui::Order::Foreground)
            .fixed_pos(screen.min)
            .interactable(false)
            .show(ctx, |ui| {
                ui.set_min_size(screen.size());
                let painter = ui.painter();
                painter.rect_filled(
                    screen,
                    egui::CornerRadius::ZERO,
                    colors.background.gamma_multiply(0.84),
                );
                let box_rect =
                    egui::Rect::from_center_size(screen.center(), egui::vec2(440.0, 140.0));
                let accent = if connected {
                    colors.primary.background
                } else {
                    colors.warning.background
                };
                painter.rect(
                    box_rect,
                    egui::CornerRadius::same(12),
                    colors.group_box.background,
                    egui::Stroke::new(2.0, accent),
                    egui::StrokeKind::Inside,
                );
                let headline = if connected {
                    "Drop route file(s) to send to Garmin/NewFiles/"
                } else {
                    "Connect a Garmin Edge first to transfer courses"
                };
                let sub = "Supports .gpx, .tcx, .fit, and .crs course files";
                painter.text(
                    egui::pos2(box_rect.center().x, box_rect.center().y - 12.0),
                    egui::Align2::CENTER_CENTER,
                    headline,
                    egui::FontId::proportional(15.5),
                    colors.foreground,
                );
                painter.text(
                    egui::pos2(box_rect.center().x, box_rect.center().y + 14.0),
                    egui::Align2::CENTER_CENTER,
                    sub,
                    egui::FontId::proportional(12.0),
                    colors.muted_foreground,
                );
            });
    }

    if !dropped_paths.is_empty() {
        app.send_course_paths(dropped_paths);
    }
}

/// Draws a sidebar Navigation item with distinct, theme-derived Active vs. Hover colours:
/// active items use a primary-accent tint, while hovering an inactive item uses a subtle
/// neutral `sidebar.accent` surface fill.
fn sidebar_nav_item(
    ui: &mut egui::Ui,
    label: &str,
    icon: Icon,
    active: bool,
    badge: Option<usize>,
) -> egui::Response {
    let theme = tokens(ui.ctx());
    let colors = &theme.colors;
    let row = theme.shape.metrics.sidebar_row;
    let size = egui::vec2(ui.available_width(), row.height);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let hovered = response.hovered();

    let radius = row.radius.resolve(&theme, rect.height());
    let painter = ui.painter();

    let (bg, icon_color, text_color) = if active {
        let alpha = if hovered { 0.24 } else { 0.17 };
        (
            colors.primary.background.gamma_multiply(alpha),
            colors.primary.background,
            colors.foreground,
        )
    } else if hovered {
        (
            colors.sidebar.accent.gamma_multiply(0.55),
            colors.sidebar.accent_foreground,
            colors.sidebar.accent_foreground,
        )
    } else {
        (
            egui::Color32::TRANSPARENT,
            colors.sidebar.foreground,
            colors.sidebar.foreground,
        )
    };

    if bg != egui::Color32::TRANSPARENT {
        painter.rect_filled(rect, egui::CornerRadius::from(radius), bg);
    }

    let icon_x = rect.left() + row.padding.x;
    let icon_rect = egui::Rect::from_min_size(
        egui::pos2(icon_x, rect.center().y - 8.0),
        egui::Vec2::splat(16.0),
    );
    ui_icon(icon).tint(icon_color).paint_at(ui, icon_rect);

    let text_x = icon_x + 16.0 + 8.0;
    let body_size = theme.shape.type_scale.body.size;
    painter.text(
        egui::pos2(text_x, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(body_size),
        text_color,
    );

    if let Some(count) = badge.filter(|&c| c > 0) {
        let badge_text = if count > 99 {
            "99+".to_owned()
        } else {
            count.to_string()
        };
        let badge_h = 18.0;
        let badge_w = (badge_text.len() as f32 * 6.5 + 10.0).max(badge_h);
        let badge_rect = egui::Rect::from_min_size(
            egui::pos2(
                rect.right() - row.padding.x - badge_w,
                rect.center().y - badge_h / 2.0,
            ),
            egui::vec2(badge_w, badge_h),
        );
        painter.rect_filled(
            badge_rect,
            egui::CornerRadius::from(badge_h / 2.0),
            theme.hues.red,
        );
        painter.text(
            badge_rect.center(),
            egui::Align2::CENTER_CENTER,
            badge_text,
            egui::FontId::proportional(10.5),
            egui::Color32::WHITE,
        );
    }

    response
}

/// Draws the rounded `fastframe-ui` Settings toggle button in the sidebar footer,
/// highlighted with `ButtonRole::Primary` while the Settings screen is active.
fn sidebar_settings_button(
    ui: &mut egui::Ui,
    active: bool,
    return_tab: ActiveTab,
) -> egui::Response {
    let tip = if active {
        format!("Back to {} (Ctrl+,)", return_tab.label())
    } else {
        "Settings (Ctrl+,)".to_owned()
    };
    let mut btn = Button::icon_only(ui_icon(Icon::Settings))
        .small()
        .tooltip(tip);
    if active {
        btn = btn.role(ButtonRole::Primary);
    }
    ui.add(btn)
}

/// Renders the `@username` and Globe-prefixed location metadata row used in
/// both the sidebar footer (`compact = true`) and the Settings Garmin Connect
/// profile header (`compact = false`).
pub(super) fn show_profile_meta_row(
    ui: &mut egui::Ui,
    profile: Option<&crate::ledger::GarminProfile>,
    fallback: &str,
    compact: bool,
    tooltip: Option<&str>,
) {
    let muted = tokens(ui.ctx()).colors.muted_foreground;
    let username = profile.and_then(|p| p.username.as_deref());
    let location = profile.and_then(|p| p.location.as_deref());

    let apply_tip = |resp: egui::Response| {
        if let Some(tip) = tooltip {
            resp.on_hover_text(tip);
        }
    };

    if username.is_none() && location.is_none() {
        apply_tip(
            ui.add(
                Label::new(fallback)
                    .font(TextRole::Caption)
                    .color(muted)
                    .max_lines(1),
            ),
        );
        return;
    }

    let icon_size = if compact { 11.0 } else { 12.0 };
    let location_left_pad = if compact { 8.0 } else { 10.0 };
    let icon_gap = if compact { 3.0 } else { 4.0 };

    let row_resp = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            if let Some(u) = username {
                apply_tip(
                    ui.add(
                        Label::new(format!("@{u}"))
                            .font(TextRole::Caption)
                            .color(muted)
                            .max_lines(1),
                    ),
                );
            }
            if let Some(loc) = location {
                if username.is_some() {
                    ui.add_space(location_left_pad);
                }
                if !compact || ui.available_width() >= icon_size + 4.0 {
                    apply_tip(ui.add(Icon::Globe.size(icon_size).color(muted)));
                    ui.add_space(icon_gap);
                    apply_tip(
                        ui.add(
                            Label::new(loc)
                                .font(TextRole::Caption)
                                .color(muted)
                                .max_lines(1),
                        ),
                    );
                }
            }
        })
        .response;
    apply_tip(row_resp);
}

fn handle_keyboard_shortcuts(app: &mut EdgeSyncApp, ctx: &egui::Context) {
    let typing = ctx.egui_wants_keyboard_input();

    if app.show_shortcuts_dialog {
        let close = ctx.input(|i| {
            i.events.iter().any(|ev| match ev {
                egui::Event::Key {
                    key: egui::Key::Escape,
                    pressed: true,
                    ..
                } => true,
                egui::Event::Key {
                    key: egui::Key::Questionmark,
                    pressed: true,
                    ..
                } if !typing => true,
                egui::Event::Key {
                    key: egui::Key::Slash,
                    pressed: true,
                    modifiers,
                    ..
                } if !typing && modifiers.shift => true,
                egui::Event::Text(t) if !typing && t == "?" => true,
                _ => false,
            })
        });
        if close {
            app.show_shortcuts_dialog = false;
        }
        return;
    }

    if app.has_open_modal() {
        return;
    }

    let (
        cmd_comma,
        cmd_1,
        cmd_2,
        cmd_3,
        cmd_f,
        cmd_r,
        cmd_shift_r,
        cmd_e,
        cmd_enter,
        cmd_a,
        slash,
        question,
        enter,
        escape,
    ) = ctx.input(|i| {
        let key_with = |target: egui::Key, want_cmd: bool, want_shift: bool| {
            i.events.iter().any(|ev| {
                matches!(
                    ev,
                    egui::Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    } if *key == target
                        && (modifiers.command || modifiers.ctrl) == want_cmd
                        && modifiers.shift == want_shift
                        && !modifiers.alt
                )
            })
        };
        let question_text = i
            .events
            .iter()
            .any(|ev| matches!(ev, egui::Event::Text(t) if t == "?"));
        let question_key = i.events.iter().any(|ev| {
            matches!(
                ev,
                egui::Event::Key {
                    key: egui::Key::Questionmark,
                    pressed: true,
                    modifiers,
                    ..
                } if !modifiers.command && !modifiers.ctrl && !modifiers.alt
            )
        });
        (
            key_with(egui::Key::Comma, true, false),
            key_with(egui::Key::Num1, true, false),
            key_with(egui::Key::Num2, true, false),
            key_with(egui::Key::Num3, true, false),
            key_with(egui::Key::F, true, false),
            key_with(egui::Key::R, true, false),
            key_with(egui::Key::R, true, true),
            key_with(egui::Key::E, true, false),
            key_with(egui::Key::Enter, true, false),
            key_with(egui::Key::A, true, false),
            key_with(egui::Key::Slash, false, false),
            question_key || question_text,
            key_with(egui::Key::Enter, false, false),
            key_with(egui::Key::Escape, false, false),
        )
    });

    if cmd_comma {
        app.toggle_settings();
        return;
    }
    if cmd_1 {
        app.navigate_to(ActiveTab::Rides);
        return;
    }
    if cmd_2 {
        app.navigate_to(ActiveTab::Courses);
        return;
    }
    if cmd_3 {
        app.navigate_to(ActiveTab::Gear);
        return;
    }
    if cmd_f || (!typing && slash) {
        if matches!(app.active_tab, ActiveTab::Rides | ActiveTab::Gear) {
            app.focus_search_requested = true;
        }
        return;
    }
    if cmd_shift_r {
        app.reconcile_with_garmin();
        return;
    }
    if cmd_r {
        match app.active_tab {
            ActiveTab::Gear => match app.gear_platform {
                GearPlatform::Garmin => app.refresh_garmin_gear(),
                GearPlatform::Strava => app.refresh_strava_gear(),
            },
            ActiveTab::Rides if app.activity_source == ActivityViewSource::Archive => {
                app.refresh_archive_now();
            }
            _ => app.poll_device_now(),
        }
        return;
    }
    if cmd_e {
        app.eject_current_device();
        return;
    }
    if cmd_enter && app.active_tab == ActiveTab::Rides {
        if !app.selected_rides.is_empty() {
            app.sync_selected_rides();
        } else if app.activity_source == ActivityViewSource::Device {
            app.sync_unsynced_rides();
        }
        return;
    }

    if typing {
        return;
    }

    if question {
        app.show_shortcuts_dialog = true;
        return;
    }

    if cmd_a && app.active_tab == ActiveTab::Rides {
        app.selected_rides = app
            .active_activities()
            .iter()
            .map(|a| a.sha256.clone())
            .collect();
        return;
    }

    if enter && app.active_tab == ActiveTab::Rides {
        match app.selected_rides.len() {
            1 => {
                if let Some(sha) = app.selected_rides.iter().next().cloned() {
                    app.open_ride_editor(&sha);
                }
            }
            n if n > 1 => app.open_batch_editor(),
            _ => {}
        }
        return;
    }

    if escape && app.active_tab == ActiveTab::Rides {
        if !app.selected_rides.is_empty() {
            app.selected_rides.clear();
        } else if !app.search_query.is_empty() {
            app.search_query.clear();
        } else if app.status_filter != ActivityStatusFilter::All {
            app.status_filter = ActivityStatusFilter::All;
        }
    }
}

fn show_shortcuts_dialog(app: &mut EdgeSyncApp, ctx: &egui::Context) {
    if !app.show_shortcuts_dialog {
        return;
    }
    let mut open = app.show_shortcuts_dialog;
    let shortcuts: &[(&str, &str)] = &[
        ("Ctrl+,", "Toggle Settings (returns to last section)"),
        ("Ctrl+1 / 2 / 3", "Switch to Activities / Courses / Gear"),
        ("Ctrl+F  or  /", "Focus filter / search input"),
        ("Enter", "Edit selected activity (or Batch Edit if 2+)"),
        ("Ctrl+Enter", "Sync selected activities (or all new)"),
        ("Ctrl+R", "Refresh current view (Device, Archive, or Gear)"),
        ("Ctrl+Shift+R", "Reconcile activities with Garmin Connect"),
        ("Ctrl+E", "Safely eject connected Garmin Edge"),
        ("Ctrl+A", "Select all activities in current view"),
        ("Esc", "Clear selection or active filter"),
        ("?", "Show or hide this shortcuts reference"),
    ];

    let mut close_clicked = false;
    Dialog::new("edgesync-shortcuts-dialog")
        .title("Keyboard Shortcuts")
        .width(460.0)
        .footer(|ui| {
            if ui.add(Button::primary("Close")).clicked() {
                close_clicked = true;
            }
        })
        .show(ctx, &mut open, |ui| {
            let theme = tokens(ui.ctx());
            let colors = &theme.colors;
            let muted = colors.muted_foreground;
            for &(keys, desc) in shortcuts {
                ui.horizontal(|ui| {
                    egui::Frame::NONE
                        .fill(colors.secondary.background.gamma_multiply(0.65))
                        .stroke(egui::Stroke::new(1.0, colors.border))
                        .corner_radius(egui::CornerRadius::same(5))
                        .inner_margin(egui::Margin::symmetric(7, 3))
                        .show(ui, |ui| {
                            ui.set_min_width(116.0);
                            ui.add(egui::Label::new(
                                egui::RichText::new(keys)
                                    .font(egui::FontId::monospace(11.5))
                                    .color(colors.foreground),
                            ));
                        });
                    ui.add_space(10.0);
                    ui.add(Label::new(desc).font(TextRole::Caption).color(muted));
                });
                ui.add_space(4.0);
            }
        });

    if close_clicked || !open {
        app.show_shortcuts_dialog = false;
    }
}

fn show_garmin_disabled_startup_dialog(app: &mut EdgeSyncApp, ctx: &egui::Context) {
    if !app.show_garmin_disabled_startup_alert {
        return;
    }
    let mut open = app.show_garmin_disabled_startup_alert;
    let resp = AlertDialog::new("garmin-disabled-startup-alert")
        .icon(ui_icon(Icon::TriangleAlert))
        .title("Garmin Connect Sync Is Disabled")
        .description(
            "Garmin Connect syncing is currently turned off in Settings. Activities synced in this \
             session will not be uploaded to Garmin Connect unless you re-enable it.",
        )
        .confirm()
        .ok_text("Re-enable Garmin Sync")
        .cancel_text("Proceed Disabled")
        .centered()
        .show(ctx, &mut open);

    match resp.action {
        Some(AlertDialogAction::Ok) => {
            app.re_enable_garmin_sync();
        }
        Some(AlertDialogAction::Cancel) => {
            app.show_garmin_disabled_startup_alert = false;
        }
        None => {
            app.show_garmin_disabled_startup_alert = open;
        }
    }
}

fn draw_status_bar(app: &EdgeSyncApp, ui: &mut egui::Ui) {
    let theme = tokens(ui.ctx());
    let colors = &theme.colors;
    let muted = colors.muted_foreground;
    let bar_height = theme.shape.metrics.status_bar.height;

    egui::Panel::bottom("edgesync-status-bar")
        .exact_size(bar_height)
        .resizable(false)
        .frame(egui::Frame::NONE)
        .show(ui, |ui| {
            StatusBar::new().label("EdgeSync status").show(ui, |bar| {
                bar.left(|ui| {
                    if let Some(prog) = &app.sync_progress {
                        device_card::paint_status_dot(ui, colors.primary.background);
                        ui.label(format!(
                            "Syncing {}/{}: {}",
                            prog.current_index + 1,
                            prog.total,
                            prog.current_filename
                        ));
                    } else if app.reconcile_in_progress {
                        device_card::paint_status_dot(ui, colors.info.background);
                        ui.label("Reconciling activities with Garmin Connect…");
                    } else if app.backup_in_progress {
                        device_card::paint_status_dot(ui, colors.info.background);
                        ui.label("Backing up .fit activities locally…");
                    } else if app.delete_in_progress {
                        device_card::paint_status_dot(ui, colors.warning.background);
                        ui.label("Verifying backups & freeing device storage…");
                    } else if app.course_transfer_in_progress {
                        device_card::paint_status_dot(ui, colors.primary.background);
                        ui.label("Updating courses on Garmin Edge…");
                    } else {
                        match &app.device_state {
                            DeviceState::Connected(dev) => {
                                device_card::paint_status_dot(ui, colors.success.background);
                                ui.label(dev.activities_dir.to_string_lossy().as_ref());
                            }
                            DeviceState::Unmounted { target, model, .. } => {
                                device_card::paint_status_dot(ui, colors.warning.background);
                                if target.is_mtp() {
                                    ui.label(format!("Unmounted MTP: {model}"));
                                } else {
                                    ui.label(format!("Unmounted USB: {}", target.as_str()));
                                }
                            }
                            DeviceState::Disconnected => {
                                device_card::paint_status_dot(ui, muted.gamma_multiply(0.55));
                                ui.label("Watching USB & MTP mounts for a Garmin Edge…");
                            }
                        }
                    }
                });

                bar.center(|ui| {
                    ui.add(Icon::User.size(12.0).color(muted));
                    if !app.settings.sync_garmin_enabled {
                        ui.label("Garmin: disabled");
                    } else {
                        match &app.auth_state {
                            AuthState::SignedIn { display_name } => {
                                ui.label(format!("Garmin: {display_name}"));
                            }
                            AuthState::Checking | AuthState::SigningIn => {
                                ui.label("Garmin: connecting…");
                            }
                            AuthState::SignedOut => {
                                ui.label("Garmin: signed out");
                            }
                        }
                    }

                    if app.settings.sync_strava_enabled {
                        ui.add(Separator::vertical().length(12.0));
                        match &app.strava_state {
                            StravaAuthState::Connected { athlete_name } => {
                                ui.label(format!("Strava: {athlete_name}"));
                            }
                            StravaAuthState::Connecting { .. } => {
                                ui.label("Strava: authorizing…");
                            }
                            StravaAuthState::Checking => {
                                ui.label("Strava: checking…");
                            }
                            StravaAuthState::Disconnected { .. }
                            | StravaAuthState::NotConfigured => {
                                ui.label("Strava: disconnected");
                            }
                        }
                    }
                });

                bar.right(|ui| {
                    if let DeviceState::Connected(dev) = &app.device_state {
                        let total = app.activities.len();
                        let unsynced = app.unsynced_count();
                        let synced = total.saturating_sub(unsynced);
                        ui.label(format!("{unsynced} new · {synced} synced · {total} total"));
                        if let Some(storage) = dev.storage {
                            ui.add(Separator::vertical().length(12.0));
                            ui.label(format!(
                                "Storage {}%",
                                (storage.used_fraction() * 100.0).round() as u32
                            ));
                        }
                        ui.add(Separator::vertical().length(12.0));
                    }
                    ui.add(Icon::Palette.size(12.0).color(muted));
                    ui.label(app.themes.active_name());
                    ui.add(Separator::vertical().length(12.0));
                    ui.label(concat!("v", env!("CARGO_PKG_VERSION")));
                });
            });
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::{BatteryStatus, DeviceTransport, MountTarget, MountedDevice, StorageInfo};
    use crate::fit::ActivityFile;
    use fastframe_dirs::Dirs;
    use fastframe_shell::Waker;
    use std::path::PathBuf;

    fn render_frames(ctx: &egui::Context, app: &mut EdgeSyncApp, count: usize) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1080.0, 660.0),
            )),
            ..Default::default()
        };
        for _ in 0..count {
            let mut out = ctx.run_ui(input.clone(), |ui| {
                app.draw_ui(ui);
            });
            out.textures_delta.clear();
        }
    }

    #[test]
    fn renders_all_device_states_without_panicking() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let dirs = Dirs {
            config: tmp.path().join("config"),
            state: tmp.path().join("state"),
            cache: tmp.path().join("cache"),
        };
        let (mut app, _tx) = EdgeSyncApp::new(dirs, Waker::default());
        let ctx = egui::Context::default();
        egui_extras::install_image_loaders(&ctx);
        crate::icon::install_ui_icons(&ctx);
        app.attach_window(&ctx);

        // 1. Disconnected
        app.device_state = DeviceState::Disconnected;
        render_frames(&ctx, &mut app, 2);

        // 2. Unmounted (idle)
        app.device_state = DeviceState::Unmounted {
            target: MountTarget::BlockDevice("/dev/sda".into()),
            label: "GARMIN".into(),
            model: "GARMIN Flash".into(),
        };
        render_frames(&ctx, &mut app, 2);

        // 2b. Unmounted MTP (Edge 1040)
        app.device_state = DeviceState::Unmounted {
            target: MountTarget::MtpUri("mtp://Garmin_Edge_1040_3412345678/".into()),
            label: "MTP".into(),
            model: "Garmin Edge 1040".into(),
        };
        render_frames(&ctx, &mut app, 2);

        // 3. Unmounted (mounting in progress)
        app.mount_in_progress = true;
        render_frames(&ctx, &mut app, 3);
        app.mount_in_progress = false;

        // 4. Connected with rides, selection, banner, and reconcile
        app.device_state = DeviceState::Connected(MountedDevice {
            mount_point: PathBuf::from("/run/media/test/GARMIN"),
            garmin_dir: PathBuf::from("/run/media/test/GARMIN/Garmin"),
            activities_dir: PathBuf::from("/run/media/test/GARMIN/Garmin/Activities"),
            new_files_dir: PathBuf::from("/run/media/test/GARMIN/Garmin/NewFiles"),
            courses_dir: PathBuf::from("/run/media/test/GARMIN/Garmin/Courses"),
            transport: DeviceTransport::UsbMassStorage {
                block_device: "/dev/sda".into(),
            },
            name: "Garmin Edge 500".into(),
            software_version: Some("3.30".into()),
            unit_id: Some("3812345678".into()),
            storage: Some(StorageInfo {
                total_bytes: 56_623_104,
                used_bytes: 19_293_798,
                avail_bytes: 37_329_306,
            }),
            battery: BatteryStatus::UsbCharging,
        });
        app.activities = vec![ActivityFile {
            path: PathBuf::from("/run/media/test/GARMIN/Garmin/Activities/2026-10-01-08-00-00.fit"),
            filename: "2026-10-01-08-00-00.fit".into(),
            size_bytes: 4096,
            sha256: "deadbeef".into(),
            started_at: chrono::DateTime::from_timestamp(1_760_000_000, 0),
            duration_secs: Some(3600.0),
            elapsed_secs: Some(3920.0),
            distance_m: Some(35_000.0),
            avg_speed_mps: Some(9.72),
            max_speed_mps: Some(15.4),
            avg_hr_bpm: Some(152),
            ascent_m: Some(420.0),
            sport: "Cycling".into(),
            parse_warning: None,
        }];
        app.selected_rides.insert("deadbeef".into());
        app.banner = Some(crate::app::Banner {
            kind: BannerKind::Success,
            title: "Device Mounted".into(),
            message: "Mounted /dev/sda at /run/media/test/GARMIN".into(),
        });
        render_frames(&ctx, &mut app, 3);

        // 5. Ride row right-click context menu
        let menu_id = egui::Id::unique("edgesync-ride-context-menu");
        app.context_menu_ride_sha = Some("deadbeef".into());
        fastframe_ui::Menu::open_at(&ctx, menu_id, egui::pos2(420.0, 220.0));
        render_frames(&ctx, &mut app, 2);
        egui::Popup::close_id(&ctx, menu_id);
        app.context_menu_ride_sha = None;

        // 6. Ride metadata editor dialog
        app.open_ride_editor("deadbeef");
        render_frames(&ctx, &mut app, 2);
        app.editing_ride_sha = None;

        // 7. Safe device cleanup & prune dialogs
        app.show_delete_activities_confirm = true;
        render_frames(&ctx, &mut app, 2);
        app.show_delete_activities_confirm = false;

        app.show_prune_dialog = true;
        render_frames(&ctx, &mut app, 2);
        app.show_prune_dialog = false;

        // 8. Courses tab (queued NewFiles + installed Courses + delete course confirm)
        app.courses = vec![
            crate::device::CourseFile {
                filename: "Sunday_Valley_Loop.gpx".into(),
                extension: "GPX".into(),
                path: PathBuf::from(
                    "/run/media/test/GARMIN/Garmin/NewFiles/Sunday_Valley_Loop.gpx",
                ),
                size_bytes: 18_432,
                modified: chrono::DateTime::from_timestamp(1_760_100_000, 0),
                location: crate::device::CourseLocation::QueuedNewFiles,
            },
            crate::device::CourseFile {
                filename: "River_Trail_50k.fit".into(),
                extension: "FIT".into(),
                path: PathBuf::from("/run/media/test/GARMIN/Garmin/Courses/River_Trail_50k.fit"),
                size_bytes: 42_100,
                modified: chrono::DateTime::from_timestamp(1_759_000_000, 0),
                location: crate::device::CourseLocation::InstalledCourse,
            },
        ];
        app.active_tab = ActiveTab::Courses;
        render_frames(&ctx, &mut app, 2);
        app.pending_delete_course = Some(app.courses[1].clone());
        render_frames(&ctx, &mut app, 2);
        app.pending_delete_course = None;

        // 9. Gear tab (Garmin Connect table + Add/Edit modal + Delete confirm + Strava table)
        app.auth_state = AuthState::SignedIn {
            display_name: "Rider".into(),
        };
        app.garmin_profile = Some(crate::ledger::GarminProfile {
            display_name: "Rider".into(),
            username: Some("unicyclist".into()),
            location: Some("Ottawa, ON".into()),
            user_level: Some(5),
            avatar_path: None,
        });
        app.strava_state = StravaAuthState::Connected {
            athlete_name: "Rider".into(),
        };
        app.garmin_gear = vec![
            crate::ledger::GearItem {
                id: "g-uni-36".into(),
                name: "36\" Distance Unicycle".into(),
                gear_type: "BIKE".into(),
                brand: "Nimbus".into(),
                model: "Oracle 36".into(),
                status: "ACTIVE".into(),
                first_use_date: "2025-05-01".into(),
                distance_m: Some(1_240_500.0),
                max_distance_m: Some(5_000_000.0),
                notes: "125mm cranks".into(),
                ..Default::default()
            },
            crate::ledger::GearItem {
                id: "g-uni-24".into(),
                name: "24\" MUni".into(),
                gear_type: "BIKE".into(),
                brand: "Kris Holm".into(),
                model: "KH24".into(),
                status: "RETIRED".into(),
                ..Default::default()
            },
        ];
        app.strava_bikes = vec![crate::ledger::GearItem {
            id: "b1".into(),
            name: "36\" Distance Unicycle".into(),
            primary: true,
            gear_type: "BIKE".into(),
            status: "ACTIVE".into(),
            distance_m: Some(980_000.0),
            ..Default::default()
        }];
        app.settings.default_garmin_gear_id = Some("g-uni-36".into());
        app.active_tab = ActiveTab::Gear;
        app.gear_platform = crate::app::GearPlatform::Garmin;
        app.gear_show_retired = true;
        render_frames(&ctx, &mut app, 2);

        app.open_add_gear_dialog();
        render_frames(&ctx, &mut app, 2);
        app.open_edit_gear_dialog(&app.garmin_gear[0].clone());
        render_frames(&ctx, &mut app, 2);
        app.gear_editor = None;
        app.pending_delete_gear = Some(app.garmin_gear[1].clone());
        render_frames(&ctx, &mut app, 2);
        app.pending_delete_gear = None;

        app.gear_platform = crate::app::GearPlatform::Strava;
        render_frames(&ctx, &mut app, 2);
        app.active_tab = ActiveTab::Rides;

        // 10. Startup Garmin-disabled alert dialog
        app.settings.sync_garmin_enabled = false;
        app.show_garmin_disabled_startup_alert = true;
        render_frames(&ctx, &mut app, 2);
        app.show_garmin_disabled_startup_alert = false;
        app.settings.sync_garmin_enabled = true;

        // 7. Settings tab (including Appearance Picker, Garmin Avatar + Gear card, Strava & Backup)
        app.active_tab = ActiveTab::Settings;
        render_frames(&ctx, &mut app, 2);
        app.settings.follow_system_theme = false;
        app.settings.dark_mode = false;
        render_frames(&ctx, &mut app, 2);
        app.settings.dark_mode = true;
        app.settings.follow_system_theme = true;
        app.garmin_disable_confirm_step = 1;
        render_frames(&ctx, &mut app, 2);
        app.garmin_disable_confirm_step = 2;
        render_frames(&ctx, &mut app, 2);
        app.garmin_disable_confirm_step = 0;
    }

    #[test]
    fn generate_readme_screenshots() {
        if std::env::var_os("EDGESYNC_GENERATE_SCREENSHOTS").is_none() {
            return;
        }
        use crate::app::StravaAuthState;
        use crate::ledger::{GearItem, RideMetadata, SyncSource};
        use std::collections::HashMap;
        use std::io::BufWriter;

        struct Tex {
            w: usize,
            h: usize,
            rgba: Vec<u8>,
        }

        fn apply_delta(textures: &mut HashMap<egui::TextureId, Tex>, delta: &egui::TexturesDelta) {
            for (id, deltas) in &delta.set {
                for img_delta in deltas {
                    let egui::ImageData::Color(color_img) = &img_delta.image;
                    let w = color_img.width();
                    let h = color_img.height();
                    let mut bytes = Vec::with_capacity(w * h * 4);
                    for p in color_img.pixels() {
                        bytes.extend_from_slice(&p.to_array());
                    }
                    if let Some([ox, oy]) = img_delta.pos
                        && let Some(dst) = textures.get_mut(id)
                    {
                        for y in 0..h {
                            for x in 0..w {
                                let si = (y * w + x) * 4;
                                let dx = ox + x;
                                let dy = oy + y;
                                if dx < dst.w && dy < dst.h {
                                    let di = (dy * dst.w + dx) * 4;
                                    dst.rgba[di..di + 4].copy_from_slice(&bytes[si..si + 4]);
                                }
                            }
                        }
                    } else {
                        textures.insert(*id, Tex { w, h, rgba: bytes });
                    }
                }
            }
            for id in &delta.free {
                textures.remove(id);
            }
        }

        fn sample_tex(tex: &Tex, u: f32, v: f32) -> [f32; 4] {
            let x = (u * tex.w as f32 - 0.5).clamp(0.0, (tex.w - 1) as f32);
            let y = (v * tex.h as f32 - 0.5).clamp(0.0, (tex.h - 1) as f32);
            let x0 = x.floor() as usize;
            let y0 = y.floor() as usize;
            let x1 = (x0 + 1).min(tex.w - 1);
            let y1 = (y0 + 1).min(tex.h - 1);
            let wx = x - x0 as f32;
            let wy = y - y0 as f32;
            let px = |ix: usize, iy: usize| {
                let i = (iy * tex.w + ix) * 4;
                [
                    tex.rgba[i] as f32 / 255.0,
                    tex.rgba[i + 1] as f32 / 255.0,
                    tex.rgba[i + 2] as f32 / 255.0,
                    tex.rgba[i + 3] as f32 / 255.0,
                ]
            };
            let p00 = px(x0, y0);
            let p10 = px(x1, y0);
            let p01 = px(x0, y1);
            let p11 = px(x1, y1);
            let mut out = [0.0f32; 4];
            for c in 0..4 {
                let top = p00[c] + (p10[c] - p00[c]) * wx;
                let bot = p01[c] + (p11[c] - p01[c]) * wx;
                out[c] = top + (bot - top) * wy;
            }
            out
        }

        #[allow(clippy::too_many_arguments)]
        fn rasterize_frame(
            ctx: &egui::Context,
            app: &mut EdgeSyncApp,
            textures: &mut HashMap<egui::TextureId, Tex>,
            sim_time: &mut f64,
            logical_w: f32,
            logical_h: f32,
            ppp: f32,
            warmup_frames: usize,
            out_path: &std::path::Path,
        ) {
            ctx.set_pixels_per_point(ppp);

            let mut final_shapes = Vec::new();
            for _ in 0..warmup_frames {
                *sim_time += 0.25;
                let input = egui::RawInput {
                    time: Some(*sim_time),
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(logical_w, logical_h),
                    )),
                    ..Default::default()
                };
                let mut out = ctx.run_ui(input, |ui| {
                    app.draw_ui(ui);
                });
                apply_delta(textures, &out.textures_delta);
                out.textures_delta.clear();
                final_shapes = out.shapes;
            }

            let clipped = ctx.tessellate(final_shapes, ppp);
            let pw = (logical_w * ppp).round() as usize;
            let ph = (logical_h * ppp).round() as usize;
            let bg = tokens(ctx).colors.background;
            let mut fb = vec![0u8; pw * ph * 4];
            for px in fb.as_chunks_mut::<4>().0 {
                *px = [bg.r(), bg.g(), bg.b(), 255];
            }

            for egui::ClippedPrimitive {
                clip_rect,
                primitive,
            } in clipped
            {
                let egui::epaint::Primitive::Mesh(mesh) = primitive else {
                    continue;
                };
                let tex = textures.get(&mesh.texture_id);
                let cx0 = (clip_rect.min.x * ppp).floor().max(0.0) as usize;
                let cy0 = (clip_rect.min.y * ppp).floor().max(0.0) as usize;
                let cx1 = (clip_rect.max.x * ppp).ceil().min(pw as f32) as usize;
                let cy1 = (clip_rect.max.y * ppp).ceil().min(ph as f32) as usize;
                if cx0 >= cx1 || cy0 >= cy1 {
                    continue;
                }

                for tri in mesh.indices.as_chunks::<3>().0 {
                    let v0 = mesh.vertices[tri[0] as usize];
                    let v1 = mesh.vertices[tri[1] as usize];
                    let v2 = mesh.vertices[tri[2] as usize];

                    let (x0, y0) = (v0.pos.x * ppp, v0.pos.y * ppp);
                    let (x1, y1) = (v1.pos.x * ppp, v1.pos.y * ppp);
                    let (x2, y2) = (v2.pos.x * ppp, v2.pos.y * ppp);

                    let min_x = x0.min(x1).min(x2).floor().max(cx0 as f32) as usize;
                    let max_x = x0.max(x1).max(x2).ceil().min(cx1 as f32) as usize;
                    let min_y = y0.min(y1).min(y2).floor().max(cy0 as f32) as usize;
                    let max_y = y0.max(y1).max(y2).ceil().min(cy1 as f32) as usize;

                    let area = (x1 - x0) * (y2 - y0) - (y1 - y0) * (x2 - x0);
                    if area.abs() < 1e-5 {
                        continue;
                    }
                    let inv_area = 1.0 / area;

                    let c0 = v0.color.to_array().map(|c| c as f32 / 255.0);
                    let c1 = v1.color.to_array().map(|c| c as f32 / 255.0);
                    let c2 = v2.color.to_array().map(|c| c as f32 / 255.0);

                    for py in min_y..max_y {
                        let y = py as f32 + 0.5;
                        for px in min_x..max_x {
                            let x = px as f32 + 0.5;
                            let w0 = ((x1 - x) * (y2 - y) - (y1 - y) * (x2 - x)) * inv_area;
                            let w1 = ((x2 - x) * (y0 - y) - (y2 - y) * (x0 - x)) * inv_area;
                            let w2 = 1.0 - w0 - w1;
                            if w0 < -1e-4 || w1 < -1e-4 || w2 < -1e-4 {
                                continue;
                            }

                            let u = w0 * v0.uv.x + w1 * v1.uv.x + w2 * v2.uv.x;
                            let v = w0 * v0.uv.y + w1 * v1.uv.y + w2 * v2.uv.y;
                            let tc = tex.map_or([1.0, 1.0, 1.0, 1.0], |t| sample_tex(t, u, v));

                            // Premultiplied vertex color * premultiplied texture color
                            let sr = (w0 * c0[0] + w1 * c1[0] + w2 * c2[0]) * tc[0];
                            let sg = (w0 * c0[1] + w1 * c1[1] + w2 * c2[1]) * tc[1];
                            let sb = (w0 * c0[2] + w1 * c1[2] + w2 * c2[2]) * tc[2];
                            let sa = (w0 * c0[3] + w1 * c1[3] + w2 * c2[3]) * tc[3];
                            if sa <= 0.001 {
                                continue;
                            }

                            let di = (py * pw + px) * 4;
                            let dr = fb[di] as f32 / 255.0;
                            let dg = fb[di + 1] as f32 / 255.0;
                            let db = fb[di + 2] as f32 / 255.0;
                            let inv_a = 1.0 - sa.clamp(0.0, 1.0);
                            fb[di] = ((sr + dr * inv_a).clamp(0.0, 1.0) * 255.0).round() as u8;
                            fb[di + 1] = ((sg + dg * inv_a).clamp(0.0, 1.0) * 255.0).round() as u8;
                            fb[di + 2] = ((sb + db * inv_a).clamp(0.0, 1.0) * 255.0).round() as u8;
                            fb[di + 3] = 255;
                        }
                    }
                }
            }

            if let Some(parent) = out_path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let file = std::fs::File::create(out_path).expect("create screenshot png");
            let mut encoder = png::Encoder::new(BufWriter::new(file), pw as u32, ph as u32);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().expect("png header");
            writer.write_image_data(&fb).expect("png data");
        }

        let tmp = tempfile::tempdir().expect("tempdir");
        let dirs = Dirs {
            config: tmp.path().join("config"),
            state: tmp.path().join("state"),
            cache: tmp.path().join("cache"),
        };
        let (mut app, _tx) = EdgeSyncApp::new(dirs, Waker::default());
        let ctx = egui::Context::default();
        egui_extras::install_image_loaders(&ctx);
        crate::icon::install_ui_icons(&ctx);
        let fonts = fastframe_fonts::FontSetup::default().definitions();
        ctx.set_fonts(fonts);
        app.settings.follow_system_theme = false;
        app.settings.dark_mode = true;
        app.settings.custom_theme = Some("Tokyo Night.json".into());
        app.themes.poll(app.settings.custom_theme.clone());
        app.attach_window(&ctx);

        // Populate realistic made-up device, accounts, gear, and cycling activities
        app.auth_state = AuthState::SignedIn {
            display_name: "Alex Morgan".into(),
        };
        app.garmin_profile = Some(crate::ledger::GarminProfile {
            display_name: "Alex Morgan".into(),
            username: Some("alexm_rides".into()),
            location: Some("Boulder, CO".into()),
            user_level: Some(6),
            avatar_path: None,
        });
        app.strava_state = StravaAuthState::Connected {
            athlete_name: "Alex Morgan".into(),
        };
        app.settings.sync_strava_enabled = true;
        app.strava_client_id_input = "148290".into();
        app.garmin_gear = vec![
            GearItem {
                id: "g-canyon".into(),
                name: "Canyon Ultimate CF SL".into(),
                primary: true,
                gear_type: "BIKE".into(),
                brand: "Canyon".into(),
                model: "Ultimate CF SL".into(),
                status: "ACTIVE".into(),
                distance_m: Some(2_410_000.0),
                ..Default::default()
            },
            GearItem {
                id: "g-diverge".into(),
                name: "Specialized Diverge".into(),
                primary: false,
                gear_type: "BIKE".into(),
                brand: "Specialized".into(),
                model: "Diverge".into(),
                status: "ACTIVE".into(),
                distance_m: Some(890_000.0),
                ..Default::default()
            },
        ];
        app.strava_bikes = vec![
            GearItem {
                id: "b918273".into(),
                name: "Canyon Ultimate".into(),
                primary: true,
                gear_type: "BIKE".into(),
                status: "ACTIVE".into(),
                distance_m: Some(2_410_000.0),
                ..Default::default()
            },
            GearItem {
                id: "b918274".into(),
                name: "Diverge Gravel".into(),
                primary: false,
                gear_type: "BIKE".into(),
                status: "ACTIVE".into(),
                distance_m: Some(890_000.0),
                ..Default::default()
            },
        ];
        app.settings.default_garmin_gear_id = Some("g-canyon".into());
        app.settings.default_strava_gear_id = Some("b918273".into());

        app.device_state = DeviceState::Connected(MountedDevice {
            mount_point: PathBuf::from("/run/media/alex/GARMIN"),
            garmin_dir: PathBuf::from("/run/media/alex/GARMIN/Garmin"),
            activities_dir: PathBuf::from("/run/media/alex/GARMIN/Garmin/Activities"),
            new_files_dir: PathBuf::from("/run/media/alex/GARMIN/Garmin/NewFiles"),
            courses_dir: PathBuf::from("/run/media/alex/GARMIN/Garmin/Courses"),
            transport: DeviceTransport::UsbMassStorage {
                block_device: "/dev/sda".into(),
            },
            name: "Garmin Edge 500".into(),
            software_version: Some("3.30".into()),
            unit_id: Some("3841029481".into()),
            storage: Some(StorageInfo {
                total_bytes: 56_623_104,
                used_bytes: 19_818_086,
                avail_bytes: 36_805_018,
            }),
            battery: BatteryStatus::UsbCharging,
        });

        let mk_act =
            |sha: &str, fname: &str, ts: i64, dist_m: f64, dur_s: f64, ascent_m: f64, hr: u16| {
                ActivityFile {
                    path: PathBuf::from(format!(
                        "/run/media/alex/GARMIN/Garmin/Activities/{fname}"
                    )),
                    filename: fname.into(),
                    size_bytes: 48_120,
                    sha256: sha.into(),
                    started_at: chrono::DateTime::from_timestamp(ts, 0),
                    duration_secs: Some(dur_s),
                    elapsed_secs: Some(dur_s + 240.0),
                    distance_m: Some(dist_m),
                    avg_speed_mps: Some(dist_m / dur_s),
                    max_speed_mps: Some((dist_m / dur_s) * 1.65),
                    avg_hr_bpm: Some(hr),
                    ascent_m: Some(ascent_m),
                    sport: "Cycling".into(),
                    parse_warning: None,
                }
            };

        app.activities = vec![
            ActivityFile {
                path: PathBuf::from(
                    "/run/media/alex/GARMIN/Garmin/Activities/2026-10-12-07-17-05.fit",
                ),
                filename: "2026-10-12-07-17-05.fit".into(),
                size_bytes: 68_420,
                sha256: "sha-01".into(),
                started_at: chrono::DateTime::from_timestamp(1_791_789_425, 0),
                duration_secs: Some(5_919.0),
                elapsed_secs: Some(5_980.0),
                distance_m: Some(42_150.0),
                avg_speed_mps: Some(42_150.0 / 5_919.0),
                max_speed_mps: Some(32.3 / 3.6),
                avg_hr_bpm: Some(154),
                ascent_m: Some(133.0),
                sport: "Cycling".into(),
                parse_warning: None,
            },
            mk_act(
                "sha-02",
                "2026-10-10-17-32-11.fit",
                1_791_653_531,
                28_400.0,
                3_372.0,
                210.0,
                146,
            ),
            mk_act(
                "sha-03",
                "2026-10-08-06-45-00.fit",
                1_791_441_900,
                42_600.0,
                5_040.0,
                390.0,
                149,
            ),
            mk_act(
                "sha-04",
                "2026-10-05-08-10-22.fit",
                1_791_187_822,
                104_200.0,
                12_480.0,
                1_140.0,
                151,
            ),
            mk_act(
                "sha-05",
                "2026-10-02-18-05-04.fit",
                1_790_964_304,
                24_100.0,
                3_100.0,
                165.0,
                138,
            ),
            mk_act(
                "sha-06",
                "2026-09-29-07-20-18.fit",
                1_790_666_418,
                51_900.0,
                6_180.0,
                520.0,
                156,
            ),
            mk_act(
                "sha-07",
                "2026-09-24-16-40-52.fit",
                1_790_268_052,
                19_500.0,
                2_530.0,
                125.0,
                131,
            ),
        ];

        app.ledger.set_draft(
            "sha-01".into(),
            RideMetadata {
                title: "Düsseldorf Marathon".into(),
                description:
                    "Fast Rhine riverfront course with steady effort through 20 km/h crosswinds."
                        .into(),
                sport_type: "Ride".into(),
                garmin_gear_id: Some("g-canyon".into()),
                strava_gear_id: Some("b918273".into()),
                commute: false,
                trainer: false,
            },
        );
        app.ledger.set_draft(
            "sha-03".into(),
            RideMetadata {
                title: "Riverfront Intervals".into(),
                ..Default::default()
            },
        );
        app.ledger.set_draft(
            "sha-04".into(),
            RideMetadata {
                title: "Autumn Valley Century".into(),
                ..Default::default()
            },
        );

        // Synced to both Garmin & Strava
        for (sha, fname, gid, sid) in [
            ("sha-03", "2026-10-08-06-45-00.fit", "1782001", "1284001"),
            ("sha-04", "2026-10-05-08-10-22.fit", "1782002", "1284002"),
        ] {
            app.ledger
                .record(sha.into(), fname.into(), Some(gid.into()), false);
            app.ledger.record_strava(
                sha.into(),
                fname.into(),
                Some(sid.into()),
                SyncSource::Uploaded,
            );
        }
        // Reconciled on Garmin (and synced to Strava)
        app.ledger.record_with_source(
            "sha-05".into(),
            "2026-10-02-18-05-04.fit".into(),
            Some("1781990".into()),
            SyncSource::Reconciled,
        );
        app.ledger.record_strava(
            "sha-05".into(),
            "2026-10-02-18-05-04.fit".into(),
            Some("1283990".into()),
            SyncSource::Uploaded,
        );
        // Garmin Only (partial!)
        app.ledger.record_with_source(
            "sha-06".into(),
            "2026-09-29-07-20-18.fit".into(),
            Some("1781981".into()),
            SyncSource::Reconciled,
        );
        // Marked synced locally
        app.ledger.record_with_source(
            "sha-07".into(),
            "2026-09-24-16-40-52.fit".into(),
            None,
            SyncSource::Manual,
        );
        app.ledger.record_strava(
            "sha-07".into(),
            "2026-09-24-16-40-52.fit".into(),
            None,
            SyncSource::Manual,
        );

        app.selected_rides.insert("sha-01".into());

        let out_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("docs/screenshots");
        let mut textures = HashMap::new();
        let mut sim_time = 1.0f64;

        // 1. Main Activities view
        rasterize_frame(
            &ctx,
            &mut app,
            &mut textures,
            &mut sim_time,
            1140.0,
            740.0,
            1.5,
            5,
            &out_dir.join("activities.png"),
        );

        // 2. Edit Activity Details dialog (advance time so slide/fade animation completes 100%)
        app.open_ride_editor("sha-01");
        rasterize_frame(
            &ctx,
            &mut app,
            &mut textures,
            &mut sim_time,
            1140.0,
            740.0,
            1.5,
            6,
            &out_dir.join("activity-editor.png"),
        );
        // 2b. Edit Activity Details -> Analysis tab (real Düsseldorf Marathon GPX track,
        // matching Speed/Elevation curves, and dark-styled OpenStreetMap tiles)
        {
            use crate::app::{EditSheetTab, RouteColorMode, TelemetryStream};
            use crate::fit::{LapSplit, SensorSummary, TrackPoint, build_telemetry};
            use crate::map_tiles::{MapTileStyle, MapViewport, TileKey, fetch_or_load_tile};

            let start = app.activities[0]
                .started_at
                .unwrap_or_else(chrono::Utc::now);

            let raw_points: Vec<TrackPoint> = demo_route::DUSSELDORF_TRACK
                .iter()
                .map(|&(lat, lon, ele, dist_m, elapsed, speed_mps)| TrackPoint {
                    timestamp: Some(start + chrono::Duration::seconds(elapsed.round() as i64)),
                    elapsed_secs: f64::from(elapsed),
                    distance_m: Some(f64::from(dist_m)),
                    lat_deg: Some(lat),
                    lon_deg: Some(lon),
                    altitude_m: Some(f64::from(ele)),
                    speed_mps: Some(f64::from(speed_mps)),
                    hr_bpm: None,
                    cadence_rpm: None,
                    power_w: None,
                })
                .collect();

            let laps = vec![
                LapSplit {
                    index: 1,
                    distance_m: Some(21_100.0),
                    duration_secs: Some(2924.0),
                    avg_speed_mps: Some(7.22),
                    avg_hr_bpm: Some(151),
                    ascent_m: Some(68.0),
                    avg_power_w: None,
                    avg_cadence_rpm: None,
                },
                LapSplit {
                    index: 2,
                    distance_m: Some(21_050.0),
                    duration_secs: Some(2995.0),
                    avg_speed_mps: Some(7.03),
                    avg_hr_bpm: Some(157),
                    ascent_m: Some(65.0),
                    avg_power_w: None,
                    avg_cadence_rpm: None,
                },
            ];

            let telemetry = build_telemetry(
                raw_points,
                SensorSummary {
                    max_hr_bpm: Some(171),
                    avg_cadence_rpm: None,
                    max_cadence_rpm: None,
                    avg_power_w: None,
                    normalized_power_w: None,
                    calories_kcal: Some(1180),
                },
                laps,
            );

            // Preload real dark-styled OpenStreetMap tiles for Düsseldorf so the screenshot
            // renders an authentic map backdrop (falls back cleanly if offline).
            app.map_tile_style = MapTileStyle::Auto;
            let cache_dir = tmp.path().join("cache");
            if let Some(bounds) = telemetry.gps_bounds
                && let Some(layer) = app.map_tile_style.resolve(true)
            {
                let canvas = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(460.0, 152.0));
                let vp = MapViewport::fit_bounds(bounds, canvas.width(), canvas.height(), 16.0);
                for coord in vp.visible_tiles(canvas.expand(32.0)) {
                    let key = TileKey { layer, coord };
                    if let Ok(decoded) = fetch_or_load_tile(&cache_dir, key) {
                        app.insert_map_tile(key, decoded);
                    }
                }
            }

            app.edit_sheet_tab = EditSheetTab::Analysis;
            app.route_color_mode = RouteColorMode::Speed;
            app.telemetry_stream = TelemetryStream::Speed;
            app.inspected_telemetry_sha = Some("sha-01".into());
            app.inspected_telemetry_loading = false;
            app.inspected_telemetry = Some(telemetry);
            let analysis_out = std::env::var("EDGESYNC_ANALYSIS_PREVIEW")
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|_| out_dir.join("activity-analysis.png"));
            rasterize_frame(
                &ctx,
                &mut app,
                &mut textures,
                &mut sim_time,
                1140.0,
                740.0,
                1.5,
                6,
                &analysis_out,
            );
        }
        app.close_ride_editor();

        // 3. Settings view (tall enough to showcase Sync, Appearance, Garmin Connect, and Strava API v3)
        app.active_tab = ActiveTab::Settings;
        rasterize_frame(
            &ctx,
            &mut app,
            &mut textures,
            &mut sim_time,
            1140.0,
            820.0,
            1.5,
            6,
            &out_dir.join("settings.png"),
        );
    }

    #[test]
    fn settings_toggle_returns_to_previous_section() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let dirs = Dirs {
            config: tmp.path().join("config"),
            state: tmp.path().join("state"),
            cache: tmp.path().join("cache"),
        };
        let (mut app, _tx) = EdgeSyncApp::new(dirs, Waker::default());

        assert_eq!(app.active_tab, ActiveTab::Rides);
        app.toggle_settings();
        assert_eq!(app.active_tab, ActiveTab::Settings);
        app.toggle_settings();
        assert_eq!(app.active_tab, ActiveTab::Rides);

        app.navigate_to(ActiveTab::Gear);
        app.toggle_settings();
        assert_eq!(app.active_tab, ActiveTab::Settings);
        app.toggle_settings();
        assert_eq!(app.active_tab, ActiveTab::Gear);

        app.navigate_to(ActiveTab::Courses);
        app.navigate_to(ActiveTab::Settings);
        assert_eq!(app.active_tab, ActiveTab::Settings);
        app.toggle_settings();
        assert_eq!(app.active_tab, ActiveTab::Courses);
    }

    #[test]
    fn keyboard_shortcuts_and_archive_mode_work_cleanly() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let dirs = Dirs {
            config: tmp.path().join("config"),
            state: tmp.path().join("state"),
            cache: tmp.path().join("cache"),
        };
        let (mut app, _tx) = EdgeSyncApp::new(dirs, Waker::default());
        let ctx = egui::Context::default();
        egui_extras::install_image_loaders(&ctx);
        crate::icon::install_ui_icons(&ctx);
        app.attach_window(&ctx);

        let send_key = |ctx: &egui::Context,
                        app: &mut EdgeSyncApp,
                        key: egui::Key,
                        modifiers: egui::Modifiers| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1080.0, 660.0),
                )),
                events: vec![egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers,
                }],
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| app.draw_ui(ui));
            out.textures_delta.clear();
        };

        // Ctrl+2 switches to Courses, Ctrl+, toggles Settings on and back off to Courses.
        let cmd = egui::Modifiers {
            command: true,
            ctrl: true,
            ..Default::default()
        };
        send_key(&ctx, &mut app, egui::Key::Num2, cmd);
        assert_eq!(app.active_tab, ActiveTab::Courses);
        send_key(&ctx, &mut app, egui::Key::Comma, cmd);
        assert_eq!(app.active_tab, ActiveTab::Settings);
        send_key(&ctx, &mut app, egui::Key::Comma, cmd);
        assert_eq!(app.active_tab, ActiveTab::Courses);

        // Ctrl+1 returns to Activities and Offline Archive view renders both loading (skeleton)
        // and empty states cleanly without panicking.
        send_key(&ctx, &mut app, egui::Key::Num1, cmd);
        assert_eq!(app.active_tab, ActiveTab::Rides);
        app.set_activity_source(ActivityViewSource::Archive);
        app.archive_loading = true;
        render_frames(&ctx, &mut app, 2);
        app.archive_loading = false;
        render_frames(&ctx, &mut app, 2);

        // `?` opens shortcuts dialog, Esc closes it.
        send_key(
            &ctx,
            &mut app,
            egui::Key::Questionmark,
            egui::Modifiers::NONE,
        );
        assert!(app.show_shortcuts_dialog);
        render_frames(&ctx, &mut app, 2);
        send_key(&ctx, &mut app, egui::Key::Escape, egui::Modifiers::NONE);
        assert!(!app.show_shortcuts_dialog);
    }

    #[test]
    fn renders_analysis_tab_route_telemetry_and_laps_without_panicking() {
        use crate::app::{EditSheetTab, RouteColorMode, TelemetryStream};
        use crate::fit::{ActivityFile, LapSplit, SensorSummary, TrackPoint, build_telemetry};
        use crate::map_tiles::MapTileStyle;
        use chrono::TimeZone;

        let tmp = tempfile::tempdir().expect("tempdir");
        let dirs = Dirs {
            config: tmp.path().join("config"),
            state: tmp.path().join("state"),
            cache: tmp.path().join("cache"),
        };
        let (mut app, _tx) = EdgeSyncApp::new(dirs, Waker::default());
        let ctx = egui::Context::default();
        egui_extras::install_image_loaders(&ctx);
        crate::icon::install_ui_icons(&ctx);
        app.attach_window(&ctx);

        let start = chrono::Utc
            .with_ymd_and_hms(2026, 10, 12, 7, 14, 5)
            .unwrap();
        let sha = "analysis-sha-01".to_owned();
        app.activities = vec![ActivityFile {
            path: tmp.path().join("2026-10-12-07-14-05.fit"),
            filename: "2026-10-12-07-14-05.fit".into(),
            size_bytes: 98_400,
            sha256: sha.clone(),
            started_at: Some(start),
            duration_secs: Some(7440.0),
            elapsed_secs: Some(7680.0),
            distance_m: Some(64_800.0),
            avg_speed_mps: Some(8.72),
            max_speed_mps: Some(14.36),
            avg_hr_bpm: Some(154),
            ascent_m: Some(685.0),
            sport: "Cycling".into(),
            parse_warning: None,
        }];
        app.open_ride_editor(&sha);
        app.edit_sheet_tab = EditSheetTab::Analysis;
        app.map_tile_style = MapTileStyle::Off;

        let raw_points: Vec<TrackPoint> = (0..120)
            .map(|i| {
                let t = i as f64 / 119.0;
                let angle = t * std::f64::consts::TAU;
                let elev = 1640.0 + (t * std::f64::consts::PI).sin() * 420.0;
                TrackPoint {
                    timestamp: Some(start + chrono::Duration::seconds(i * 60)),
                    elapsed_secs: (i * 60) as f64,
                    distance_m: Some(t * 64_800.0),
                    lat_deg: Some(40.02 + angle.sin() * 0.028),
                    lon_deg: Some(-105.27 + angle.cos() * 0.042),
                    altitude_m: Some(elev),
                    speed_mps: Some(8.5 + (t * 6.0).cos() * 2.4),
                    hr_bpm: Some((140.0 + (t * std::f64::consts::PI).sin() * 34.0) as u16),
                    cadence_rpm: Some(86),
                    power_w: Some(228),
                }
            })
            .collect();
        let laps = vec![
            LapSplit {
                index: 1,
                distance_m: Some(16_200.0),
                duration_secs: Some(1812.0),
                avg_speed_mps: Some(8.94),
                avg_hr_bpm: Some(146),
                ascent_m: Some(145.0),
                avg_power_w: Some(215),
                avg_cadence_rpm: Some(88),
            },
            LapSplit {
                index: 2,
                distance_m: Some(18_000.0),
                duration_secs: Some(2324.0),
                avg_speed_mps: Some(7.75),
                avg_hr_bpm: Some(164),
                ascent_m: Some(365.0),
                avg_power_w: Some(248),
                avg_cadence_rpm: Some(82),
            },
        ];
        app.inspected_telemetry_sha = Some(sha.clone());
        app.inspected_telemetry_loading = false;
        app.inspected_telemetry = Some(build_telemetry(
            raw_points,
            SensorSummary {
                max_hr_bpm: Some(176),
                avg_cadence_rpm: Some(86),
                max_cadence_rpm: Some(108),
                avg_power_w: Some(228),
                normalized_power_w: Some(241),
                calories_kcal: Some(1420),
            },
            laps,
        ));

        for &mode in RouteColorMode::ALL {
            app.route_color_mode = mode;
            render_frames(&ctx, &mut app, 1);
        }
        for &stream in TelemetryStream::ALL {
            app.telemetry_stream = stream;
            render_frames(&ctx, &mut app, 1);
        }

        app.close_ride_editor();
        assert!(app.inspected_telemetry.is_none());
    }
}
