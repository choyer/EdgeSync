//! Settings view: sync automation, Garmin Connect & double-confirm safeguards,
//! Strava API v3 integration, units, and Omarchy/preset theme picker.

use fastframe_ui::{
    Alert, AlertDialog, AlertDialogAction, Button, Clipboard, GroupBox, Icon, Input, Label,
    Progress, Separator, Tag, TextRole, Tint, Toggle,
};

use crate::app::{ActiveTab, AuthState, EdgeSyncApp, GearPlatform, StravaAuthState};
use crate::icon::ui_icon;

/// Renders the Settings page inside the main panel.
pub fn show(app: &mut EdgeSyncApp, ui: &mut egui::Ui) {
    let muted = fastframe_ui::tokens(ui.ctx()).colors.muted_foreground;
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let mut settings_changed = false;

            // --- Sync & Device ---
            GroupBox::new().title("Sync & Device").show(ui, |ui| {
                if ui
                    .add(
                        Toggle::new(
                            &mut app.settings.auto_sync,
                            "Auto-sync when Garmin Edge connects",
                        )
                            .description("Automatically upload unsynced .fit activities as soon as the device mounts."),
                    )
                    .changed()
                {
                    settings_changed = true;
                }

                ui.add_space(8.0);
                if ui
                    .add(
                        Toggle::new(
                            &mut app.settings.auto_reconcile_on_launch,
                            "Auto-reconcile with Garmin on launch",
                        )
                        .description(
                            "Automatically check Garmin Connect on startup so activities previously uploaded elsewhere are marked as On Garmin.",
                        ),
                    )
                    .changed()
                {
                    settings_changed = true;
                }

                ui.add_space(8.0);
                if ui
                    .add(
                        Toggle::new(&mut app.settings.notify_on_connect, "Desktop notifications")
                            .description("Show native notifications when a device connects or finishes syncing."),
                    )
                    .changed()
                {
                    settings_changed = true;
                }

                ui.add_space(8.0);
                if ui
                    .add(
                        Toggle::new(&mut app.settings.minimize_to_tray, "Keep running in system tray")
                            .description("Closing the window hides EdgeSync to the bar so it keeps watching for your Garmin Edge."),
                    )
                    .changed()
                {
                    settings_changed = true;
                }

                ui.add_space(8.0);
                if ui
                    .add(
                        Toggle::new(&mut app.settings.imperial_units, "Use imperial units (mi, mph, ft)")
                            .description("Switch activity distance, average speed, and ascent between metric and imperial."),
                    )
                    .changed()
                {
                    settings_changed = true;
                }

                ui.add_space(10.0);
                ui.add(Separator::horizontal());
                ui.add_space(10.0);

                ui.add(Label::new("Custom device folder (optional)").font(TextRole::Caption));
                ui.add(
                    Label::new("Leave blank to auto-detect your USB Garmin Edge. Useful for testing or custom mount points.")
                        .font(TextRole::Caption)
                        .color(muted),
                );
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let resp = ui.add(
                        Input::new(&mut app.settings.custom_device_dir)
                            .placeholder("/run/media/you/GARMIN")
                            .width(340.0),
                    );
                    if resp.changed() {
                        settings_changed = true;
                    }
                    if !app.settings.custom_device_dir.is_empty()
                        && ui
                            .add(Button::new("Clear").icon(ui_icon(Icon::X)).small())
                            .clicked()
                    {
                        app.settings.custom_device_dir.clear();
                        settings_changed = true;
                    }
                    if ui
                        .add(Button::new("Scan Now").icon(ui_icon(Icon::Search)).small())
                        .clicked()
                    {
                        app.poll_device_now();
                    }
                });
            });

            ui.add_space(14.0);

            // --- Local Backup Archive ---
            GroupBox::new().title("Local Backup Archive").show(ui, |ui| {
                if ui
                    .add(
                        Toggle::new(
                            &mut app.settings.auto_backup_enabled,
                            "Auto-backup .fit activities locally",
                        )
                        .description(
                            "Automatically mirror detected .fit files into your local archive with SHA-256 verification before syncing or device cleanup.",
                        ),
                    )
                    .changed()
                {
                    settings_changed = true;
                }

                ui.add_space(10.0);
                let default_dir = app.default_backup_dir();
                let default_display = default_dir.to_string_lossy().into_owned();
                ui.add(Label::new("Archive folder (leave blank for default)").font(TextRole::Caption));
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let resp = ui.add(
                        Input::new(&mut app.settings.backup_dir)
                            .placeholder(default_display.as_str())
                            .width(340.0),
                    );
                    if resp.changed() {
                        settings_changed = true;
                    }
                    if !app.settings.backup_dir.is_empty()
                        && ui
                            .add(Button::new("Default").icon(ui_icon(Icon::X)).small())
                            .clicked()
                    {
                        app.settings.backup_dir.clear();
                        settings_changed = true;
                    }
                    if ui
                        .add(Button::new("Open Folder").icon(ui_icon(Icon::Folder)).small())
                        .clicked()
                    {
                        app.open_backup_archive_folder();
                    }
                });

                ui.add_space(10.0);
                let connected = matches!(
                    app.device_state,
                    crate::device::DeviceState::Connected(_)
                );
                let device_total = app.activities.len();
                let device_backed = app.backed_up_on_device_count();
                let total_archived = app.ledger.backed_up.len();
                let status_line = if connected {
                    format!(
                        "{total_archived} total activity/activities archived · {device_backed}/{device_total} on connected device backed up."
                    )
                } else {
                    format!("{total_archived} activity/activities archived locally.")
                };

                ui.horizontal(|ui| {
                    ui.add(Label::new(status_line).font(TextRole::Caption).color(muted));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let busy = app.backup_in_progress || app.delete_in_progress;
                        if ui
                            .add(
                                Button::new("Back Up Device Now")
                                    .icon(ui_icon(Icon::Download))
                                    .small()
                                    .loading(app.backup_in_progress)
                                    .disabled(!connected || device_total == 0 || busy),
                            )
                            .clicked()
                        {
                            app.backup_all_on_device();
                        }
                    });
                });
            });

            ui.add_space(14.0);

            // --- Appearance / Omarchy Theme ---
            GroupBox::new().title("Appearance").show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.add(Label::new("Active theme:").color(muted));
                    ui.add(Tag::primary(app.themes.active_name()).small());
                    if app.themes.catalog.follows_omarchy() {
                        ui.add(Tag::success("Live Omarchy Sync").small());
                    }
                });
                ui.add_space(8.0);

                let follow_selected = app.settings.custom_theme.is_none();
                ui.horizontal_wrapped(|ui| {
                    let auto_label = if app.themes.catalog.follows_omarchy() {
                        "Follow Omarchy (Auto)"
                    } else {
                        "System Default"
                    };
                    let auto_btn = if follow_selected {
                        Button::primary(auto_label).small()
                    } else {
                        Button::new(auto_label).small()
                    };
                    if ui.add(auto_btn).clicked() {
                        app.settings.custom_theme = None;
                        settings_changed = true;
                    }

                    let themes: Vec<(String, String)> = app
                        .themes
                        .catalog
                        .picker_themes()
                        .map(|t| {
                            (
                                t.filename.clone(),
                                fastframe_theme::display_name(&t.filename).to_owned(),
                            )
                        })
                        .collect();

                    for (filename, display_name) in themes {
                        let is_selected =
                            app.settings.custom_theme.as_deref() == Some(filename.as_str());
                        let btn = if is_selected {
                            Button::primary(display_name.as_str()).small()
                        } else {
                            Button::new(display_name.as_str()).small()
                        };
                        if ui.add(btn).clicked() {
                            app.settings.custom_theme = Some(filename);
                            settings_changed = true;
                        }
                    }
                });

                ui.add_space(8.0);
                if ui
                    .add(
                        Button::new("Reload Themes")
                            .icon(ui_icon(Icon::RefreshCw))
                            .small(),
                    )
                    .clicked()
                {
                    app.themes.reload(app.settings.custom_theme.clone());
                }
            });

            ui.add_space(14.0);

            // --- Garmin Connect Account & Sync Ledger ---
            GroupBox::new().title("Garmin Connect & Sync Ledger").show(ui, |ui| {
                let mut garmin_enabled = app.settings.sync_garmin_enabled;
                if ui
                    .add(
                        Toggle::new(&mut garmin_enabled, "Sync with Garmin Connect")
                            .description(
                                "Upload activities to Garmin Connect (enabled by default). Turning this off requires double confirmation.",
                            ),
                    )
                    .changed()
                {
                    if garmin_enabled {
                        app.settings.sync_garmin_enabled = true;
                        settings_changed = true;
                    } else {
                        app.garmin_disable_confirm_step = 1;
                    }
                }

                ui.add_space(10.0);
                ui.add(Separator::horizontal());
                ui.add_space(10.0);

                ui.horizontal(|ui| {
                    match &app.auth_state {
                        AuthState::SignedIn { display_name } => {
                            ui.add(Tag::success("Connected").small());
                            ui.add(Label::new(format!("Signed in as {display_name}")));
                        }
                        AuthState::Checking => {
                            ui.add(Tag::info("Checking…").small());
                        }
                        AuthState::SigningIn => {
                            ui.add(Tag::info("Signing in…").small());
                        }
                        AuthState::SignedOut => {
                            ui.add(Tag::warning("Not signed in").small());
                            ui.add(Label::new("Sign in to upload activities to Garmin Connect.").color(muted));
                        }
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if matches!(app.auth_state, AuthState::SignedIn { .. }) {
                            if ui
                                .add(
                                    Button::destructive("Sign Out")
                                        .icon(ui_icon(Icon::LogOut))
                                        .small(),
                                )
                                .clicked()
                            {
                                app.logout();
                            }
                        } else if ui
                            .add(Button::primary("Sign In").icon(ui_icon(Icon::Lock)).small())
                            .clicked()
                        {
                            app.open_login_dialog();
                        }
                    });
                });

                // Compact link to the dedicated Gear section
                if matches!(app.auth_state, AuthState::SignedIn { .. }) {
                    ui.add_space(10.0);
                    let default_name = app
                        .settings
                        .default_garmin_gear_id
                        .as_deref()
                        .and_then(|id| app.garmin_gear.iter().find(|g| g.id == id))
                        .map(|g| g.name.as_str())
                        .unwrap_or("None");
                    ui.horizontal(|ui| {
                        ui.add(
                            Label::new(format!("Default Garmin gear: {default_name}"))
                                .font(TextRole::Caption)
                                .color(muted),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add(Button::new("Manage Gear").icon(ui_icon(Icon::Star)).small())
                                .clicked()
                            {
                                app.gear_platform = GearPlatform::Garmin;
                                app.active_tab = ActiveTab::Gear;
                            }
                        });
                    });
                }

                ui.add_space(10.0);
                ui.add(Separator::horizontal());
                ui.add_space(10.0);

                ui.horizontal(|ui| {
                    ui.add(
                        Label::new(format!(
                            "Local sync ledger tracks {} Garmin and {} Strava upload(s).",
                            app.ledger.entries.len(),
                            app.ledger.strava_entries.len(),
                        ))
                        .color(muted),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let empty =
                            app.ledger.entries.is_empty() && app.ledger.strava_entries.is_empty();
                        if ui
                            .add(
                                Button::destructive("Clear Sync Ledger")
                                    .icon(ui_icon(Icon::Trash2))
                                    .small()
                                    .disabled(empty),
                            )
                            .clicked()
                        {
                            app.clear_ledger();
                        }
                    });
                });
            });

            ui.add_space(14.0);

            // --- Strava Direct Sync (API v3) ---
            GroupBox::new().title("Strava Direct Sync (API v3)").show(ui, |ui| {
                if ui
                    .add(
                        Toggle::new(
                            &mut app.settings.sync_strava_enabled,
                            "Enable direct Strava sync",
                        )
                        .description(
                            "Upload activities directly to Strava with custom title, notes, sport type, and bike selection.",
                        ),
                    )
                    .changed()
                {
                    settings_changed = true;
                }

                ui.add_space(8.0);
                Alert::info(
                    "Create an app at strava.com/settings/api with Authorization Callback Domain \
                     set to `localhost`. Note: Strava requires an active subscription to own an \
                     API application. If both Garmin and direct Strava sync are enabled, turn off \
                     Strava auto-sync inside Garmin Connect to prevent duplicate activities.",
                )
                .title("Strava API Setup")
                .show(ui);

                if let Some(err) = app.strava_error.clone() {
                    ui.add_space(8.0);
                    Alert::new(err.as_str()).tint(Tint::Danger).show(ui);
                }

                ui.add_space(10.0);

                let strava_state = app.strava_state.clone();
                let strava_busy = app.strava_busy;
                let has_saved_secret = matches!(
                    strava_state,
                    StravaAuthState::Disconnected { has_secret: true, .. }
                        | StravaAuthState::Connected { .. }
                );

                // Connection status & actions
                ui.horizontal(|ui| {
                    match &strava_state {
                        StravaAuthState::Connected { athlete_name } => {
                            ui.add(Tag::success("Connected").small());
                            ui.add(Label::new(format!("Signed in as {athlete_name}")));
                        }
                        StravaAuthState::Connecting { .. } => {
                            ui.add(Progress::new().small());
                            ui.add(Label::new("Waiting for Strava OAuth in browser…").color(muted));
                        }
                        StravaAuthState::Checking => {
                            ui.add(Tag::info("Checking…").small());
                        }
                        StravaAuthState::Disconnected { has_secret, .. } => {
                            ui.add(Tag::warning("Not connected").small());
                            let hint = if *has_secret {
                                "Ready to authorize with Strava."
                            } else {
                                "Save your Client Secret below to connect."
                            };
                            ui.add(Label::new(hint).color(muted));
                        }
                        StravaAuthState::NotConfigured => {
                            ui.add(Tag::new("Not configured").small());
                            ui.add(
                                Label::new("Enter your Strava API Client ID and Secret below.")
                                    .color(muted),
                            );
                        }
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        match &strava_state {
                            StravaAuthState::Connected { .. } => {
                                if ui
                                    .add(
                                        Button::destructive("Disconnect")
                                            .icon(ui_icon(Icon::LogOut))
                                            .small()
                                            .disabled(strava_busy),
                                    )
                                    .clicked()
                                {
                                    app.disconnect_strava();
                                }
                                if ui
                                    .add(
                                        Button::new("Refresh Bikes")
                                            .icon(ui_icon(Icon::RefreshCw))
                                            .small()
                                            .disabled(strava_busy),
                                    )
                                    .clicked()
                                {
                                    app.refresh_strava_gear();
                                }
                            }
                            StravaAuthState::Disconnected { has_secret, .. }
                                if ui
                                    .add(
                                        Button::primary("Connect Strava")
                                            .icon(ui_icon(Icon::ExternalLink))
                                            .small()
                                            .disabled(strava_busy || !has_secret),
                                    )
                                    .clicked() =>
                            {
                                app.connect_strava();
                            }
                            _ => {}
                        }
                    });
                });

                if let StravaAuthState::Connecting {
                    auth_url: Some(url),
                } = &strava_state
                {
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.add(
                            Label::new("Browser did not open? Copy the authorization link:")
                                .font(TextRole::Caption)
                                .color(muted),
                        );
                        ui.add(Clipboard::new(url.as_str()).label("Copy OAuth URL"));
                    });
                }

                ui.add_space(10.0);
                ui.add(Separator::horizontal());
                ui.add_space(10.0);

                // Client ID & Client Secret fields
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.add(Label::new("Client ID").font(TextRole::Caption));
                        ui.add_space(4.0);
                        ui.add(
                            Input::new(&mut app.strava_client_id_input)
                                .placeholder("e.g. 123456")
                                .width(180.0)
                                .disabled(strava_busy),
                        );
                    });
                    ui.add_space(10.0);
                    ui.vertical(|ui| {
                        ui.add(Label::new("Client Secret").font(TextRole::Caption));
                        ui.add_space(4.0);
                        let placeholder = if has_saved_secret {
                            "Saved (leave blank to keep)"
                        } else {
                            "Paste Client Secret"
                        };
                        ui.add(
                            Input::new(&mut app.strava_client_secret_input)
                                .password()
                                .mask_toggle()
                                .placeholder(placeholder)
                                .width(260.0)
                                .disabled(strava_busy),
                        );
                    });
                });

                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let can_save = !app.strava_client_id_input.trim().is_empty()
                        && (has_saved_secret || !app.strava_client_secret_input.trim().is_empty());
                    if ui
                        .add(
                            Button::new("Save Strava Credentials")
                                .icon(ui_icon(Icon::Check))
                                .small()
                                .disabled(strava_busy || !can_save),
                        )
                        .clicked()
                    {
                        app.save_strava_config();
                    }
                    ui.add(
                        Label::new("Stored privately (0600) in ~/.local/state/edgesync/strava_tokens.json")
                            .font(TextRole::Caption)
                            .color(muted),
                    );
                });

                // Compact link to the dedicated Gear section for Strava bikes
                if matches!(strava_state, StravaAuthState::Connected { .. }) {
                    ui.add_space(10.0);
                    ui.add(Separator::horizontal());
                    ui.add_space(8.0);
                    let default_bike = app
                        .settings
                        .default_strava_gear_id
                        .as_deref()
                        .and_then(|id| app.strava_bikes.iter().find(|b| b.id == id))
                        .map(|b| b.name.as_str())
                        .unwrap_or("None");
                    ui.horizontal(|ui| {
                        ui.add(
                            Label::new(format!("Default Strava bike: {default_bike}"))
                                .font(TextRole::Caption)
                                .color(muted),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add(Button::new("Manage Strava Gear").icon(ui_icon(Icon::Star)).small())
                                .clicked()
                            {
                                app.gear_platform = GearPlatform::Strava;
                                app.active_tab = ActiveTab::Gear;
                            }
                        });
                    });
                }
            });

            if settings_changed {
                app.save_settings();
                app.poll_device_now();
            }
        });

    // Double-confirmation dialogs for disabling Garmin Connect sync
    show_garmin_disable_confirm_dialogs(app, ui.ctx());
}

fn show_garmin_disable_confirm_dialogs(app: &mut EdgeSyncApp, ctx: &egui::Context) {
    if app.garmin_disable_confirm_step == 1 {
        let mut open = true;
        let resp = AlertDialog::new("disable-garmin-confirm-1")
            .icon(ui_icon(Icon::TriangleAlert))
            .title("Disable Garmin Connect sync? (1 of 2)")
            .description(
                "EdgeSync syncs to Garmin Connect by default so your activities stay backed up in \
                 your Garmin account. Are you sure you want to turn Garmin Connect syncing off?",
            )
            .confirm()
            .ok_text("Continue")
            .cancel_text("Keep Enabled")
            .centered()
            .show(ctx, &mut open);

        match resp.action {
            Some(AlertDialogAction::Ok) => {
                app.garmin_disable_confirm_step = 2;
            }
            Some(AlertDialogAction::Cancel) => {
                app.garmin_disable_confirm_step = 0;
            }
            None if !open => {
                app.garmin_disable_confirm_step = 0;
            }
            None => {}
        }
    } else if app.garmin_disable_confirm_step == 2 {
        let mut open = true;
        let resp = AlertDialog::new("disable-garmin-confirm-2")
            .icon(ui_icon(Icon::TriangleAlert))
            .title("Confirm disabling Garmin Connect sync (2 of 2)")
            .description(
                "Final confirmation: new activities will no longer upload to Garmin Connect, and \
                 EdgeSync will show a startup warning each time you launch while it remains off.",
            )
            .confirm()
            .destructive()
            .ok_text("Disable Garmin Sync")
            .cancel_text("Cancel")
            .centered()
            .show(ctx, &mut open);

        match resp.action {
            Some(AlertDialogAction::Ok) => {
                app.confirm_disable_garmin_sync();
            }
            Some(AlertDialogAction::Cancel) => {
                app.garmin_disable_confirm_step = 0;
            }
            None if !open => {
                app.garmin_disable_confirm_step = 0;
            }
            None => {}
        }
    }
}
