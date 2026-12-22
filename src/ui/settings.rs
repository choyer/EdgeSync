//! Settings view: Sync & Device, Appearance (follow-system, dark mode, searchable theme picker),
//! Garmin Connect (with large Avatar, profile metadata, default gear card, and double-confirm
//! safeguards), Strava API v3, and Local Backup Archive.

use egui::{CornerRadius, Stroke, StrokeKind};
use fastframe_ui::{
    Alert, AlertDialog, AlertDialogAction, Avatar, Badge, BadgeConfiguration, BadgeStyle, Button,
    Clipboard, GroupBox, Icon, Input, Label, Picker, PickerOption, Progress, Separator, Tag,
    TextRole, Tint, Toggle, tokens,
};

use crate::activity_icons::{ActivityCategory, ActivityIcon};
use crate::app::{ActiveTab, AuthState, EdgeSyncApp, GearPlatform, StravaAuthState};
use crate::fit;
use crate::icon::{activity_icon, ui_icon};
use crate::ledger::SportDefaults;
use crate::workflows::{self, TITLE_TEMPLATE_PRESETS};

/// Renders the Settings page inside the main panel.
pub fn show(app: &mut EdgeSyncApp, ui: &mut egui::Ui) {
    let theme = tokens(ui.ctx());
    let colors = theme.colors.clone();
    let muted = colors.muted_foreground;

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let mut settings_changed = false;

            // -----------------------------------------------------------------
            // 1. Sync & Device
            // -----------------------------------------------------------------
            GroupBox::new().title("Sync & Device").show(ui, |ui| {
                if ui
                    .add(
                        Toggle::new(
                            &mut app.settings.auto_mount_device,
                            "Auto-mount Garmin Edge when plugged in",
                        )
                        .description(
                            "Automatically mount detected USB Mass Storage (udisks2) and MTP (Edge 540/840/1040/1050 via gio/gvfs-mtp) devices.",
                        ),
                    )
                    .changed()
                {
                    settings_changed = true;
                }

                ui.add_space(8.0);
                if ui
                    .add(
                        Toggle::new(
                            &mut app.settings.auto_sync,
                            "Auto-sync when Garmin Edge connects",
                        )
                        .description(
                            "Automatically upload unsynced .fit activities as soon as the device mounts.",
                        ),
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
                            .description(
                                "Show native notifications when a device connects or finishes syncing.",
                            ),
                    )
                    .changed()
                {
                    settings_changed = true;
                }

                ui.add_space(8.0);
                if ui
                    .add(
                        Toggle::new(
                            &mut app.settings.minimize_to_tray,
                            "Keep running in system tray",
                        )
                        .description(
                            "Closing the window hides EdgeSync to the bar so it keeps watching for your Garmin Edge.",
                        ),
                    )
                    .changed()
                {
                    settings_changed = true;
                }

                ui.add_space(8.0);
                let mut autostart = app.tray_autostart_enabled;
                if ui
                    .add(
                        Toggle::new(&mut autostart, "Start in system tray at login")
                            .description(
                                "Launches EdgeSync in the system tray at login (systemd user service or XDG autostart) so plugging in a Garmin Edge syncs and backs up automatically.",
                            ),
                    )
                    .changed()
                {
                    app.set_tray_autostart(autostart);
                }

                ui.add_space(8.0);
                if ui
                    .add(
                        Toggle::new(
                            &mut app.settings.imperial_units,
                            "Use imperial units (mi, mph, ft)",
                        )
                        .description(
                            "Switch activity distance, average speed, ascent, and gear mileage between metric and imperial.",
                        ),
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
                    Label::new(
                        "Leave blank to auto-detect your USB Garmin Edge. Useful for testing or custom mount points.",
                    )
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

            // -----------------------------------------------------------------
            // 2. Appearance
            // -----------------------------------------------------------------
            GroupBox::new().title("Appearance").show(ui, |ui| {
                let follows_omarchy = app.themes.catalog.follows_omarchy();
                ui.horizontal(|ui| {
                    ui.add(Label::new("Active theme:").color(muted));
                    ui.add(Tag::primary(app.themes.active_name()).small());
                    if app.settings.follow_system_theme && follows_omarchy {
                        ui.add(Tag::success("Live Omarchy Sync").small());
                    } else if app.themes.active_is_dark() {
                        ui.add(Tag::new("Dark").small());
                    } else {
                        ui.add(Tag::new("Light").small());
                    }
                });

                ui.add_space(10.0);

                let follow_desc = if follows_omarchy {
                    "Automatically match your active Omarchy desktop theme and dark/light mode."
                } else {
                    "Automatically match your system's dark or light appearance preference."
                };
                if ui
                    .add(
                        Toggle::new(&mut app.settings.follow_system_theme, "Follow system theme")
                            .description(follow_desc),
                    )
                    .changed()
                {
                    if !app.settings.follow_system_theme {
                        app.settings.dark_mode = app.themes.active_is_dark();
                    }
                    settings_changed = true;
                }

                ui.add_space(8.0);

                let mut dark_toggle_val = if app.settings.follow_system_theme {
                    app.themes.active_is_dark()
                } else {
                    app.settings.dark_mode
                };
                if ui
                    .add(
                        Toggle::new(&mut dark_toggle_val, "Dark mode")
                            .description("On for dark mode, off for light mode.")
                            .disabled(app.settings.follow_system_theme),
                    )
                    .changed()
                {
                    app.settings.dark_mode = dark_toggle_val;
                    // If the selected preset belongs to the opposite polarity, switch to the
                    // built-in Default Dark/Light palette so the toggle takes effect immediately.
                    if let Some(filename) = app.settings.custom_theme.as_deref()
                        && let Some(found) = app.themes.catalog.find(filename)
                        && found.palette.dark != dark_toggle_val
                    {
                        app.settings.custom_theme = None;
                    }
                    settings_changed = true;
                }

                ui.add_space(12.0);
                ui.add(Label::new("Theme").font(TextRole::Caption));
                ui.add_space(4.0);

                // Collect dark and light themes from the catalog for the searchable Picker.
                let mut dark_options: Vec<PickerOption<'_, Option<String>>> = Vec::new();
                let mut light_options: Vec<PickerOption<'_, Option<String>>> = Vec::new();
                for entry in app.themes.catalog.picker_themes() {
                    let display = fastframe_theme::display_name(&entry.filename).to_owned();
                    let opt = PickerOption::new(Some(entry.filename.clone()), display)
                        .description(if entry.palette.dark { "Dark" } else { "Light" });
                    if entry.palette.dark {
                        dark_options.push(opt);
                    } else {
                        light_options.push(opt);
                    }
                }

                let default_label = if app.settings.dark_mode {
                    "Default Dark"
                } else {
                    "Default Light"
                };
                let builtin_options = vec![
                    PickerOption::new(None, default_label)
                        .description("EdgeSync built-in palette"),
                ];

                let mut selected_theme = app.settings.custom_theme.clone();
                let mut picker = Picker::new("edgesync-theme-picker", &mut selected_theme)
                    .large()
                    .searchable(true)
                    .highlight_matches(true)
                    .search_placeholder("Search themes…")
                    .placeholder("Select theme…")
                    .width(320.0)
                    .disabled(app.settings.follow_system_theme)
                    .group("Built-in", builtin_options);
                if !dark_options.is_empty() {
                    picker = picker.group("Dark Themes", dark_options);
                }
                if !light_options.is_empty() {
                    picker = picker.group("Light Themes", light_options);
                }

                let mut theme_picked = false;
                ui.horizontal(|ui| {
                    if ui.add(picker).changed() {
                        theme_picked = true;
                    }
                    ui.add_space(6.0);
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
                if theme_picked {
                    app.settings.custom_theme = selected_theme.clone();
                    if let Some(filename) = selected_theme.as_deref()
                        && let Some(found) = app.themes.catalog.find(filename)
                    {
                        app.settings.dark_mode = found.palette.dark;
                    }
                    settings_changed = true;
                }

                if app.settings.follow_system_theme {
                    ui.add_space(4.0);
                    ui.add(
                        Label::new(
                            "Turn off 'Follow system theme' above to choose a custom theme or toggle Dark mode manually.",
                        )
                        .font(TextRole::Caption)
                        .color(muted),
                    );
                }
            });

            ui.add_space(14.0);

            // -----------------------------------------------------------------
            // 3. Garmin Connect & Sync Ledger
            // -----------------------------------------------------------------
            GroupBox::new().title("Garmin Connect & Sync Ledger").show(ui, |ui| {
                let mut garmin_enabled = app.settings.sync_garmin_enabled;
                if ui
                    .add(
                        Toggle::new(&mut garmin_enabled, "Sync with Garmin Connect").description(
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

                // User profile row with Large Avatar when signed in
                let auth_state = app.auth_state.clone();
                let profile = app.garmin_profile.clone();
                let avatar_img = app.garmin_avatar_image(ui.ctx());

                match &auth_state {
                    AuthState::SignedIn { display_name } => {
                        ui.horizontal(|ui| {
                            let mut avatar = Avatar::new().name(display_name.as_str()).large();
                            if let Some(img) = avatar_img {
                                avatar = avatar.image(img);
                            }
                            let avatar_resp = ui.add(avatar);
                            let user_level = profile.as_ref().and_then(|p| p.user_level);
                            if let Some(level) = user_level {
                                let corner =
                                    avatar_resp.rect.right_bottom() + egui::vec2(-6.0, -6.0);
                                Badge::new()
                                    .count(level as usize)
                                    .color(colors.primary.background)
                                    .style(&AvatarCornerBadge)
                                    .label(format!("Garmin Connect Level {level}"))
                                    .paint_at(
                                        ui,
                                        avatar_resp.id.with("garmin-level"),
                                        corner,
                                    );
                                avatar_resp
                                    .on_hover_text(format!("Garmin Connect Badge Level {level}"));
                            }
                            ui.add_space(8.0);

                            ui.vertical(|ui| {
                                ui.horizontal(|ui| {
                                    ui.add(
                                        Label::new(display_name.as_str())
                                            .font(TextRole::Title)
                                            .text_size(15.5),
                                    );
                                    ui.add(Tag::success("Connected").small());
                                });

                                super::show_profile_meta_row(
                                    ui,
                                    profile.as_ref(),
                                    "Garmin Connect account",
                                    false,
                                    None,
                                );
                            });

                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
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
                                },
                            );
                        });

                        ui.add_space(12.0);

                        // Polished Default Garmin Gear card
                        let default_gear = app
                            .settings
                            .default_garmin_gear_id
                            .as_deref()
                            .and_then(|id| app.garmin_gear.iter().find(|g| g.id == id))
                            .cloned();
                        let imperial = app.settings.imperial_units;

                        let mut trigger_manage_gear = false;
                        let mut trigger_clear_default = false;

                        egui::Frame::NONE
                            .fill(colors.secondary.background.gamma_multiply(0.45))
                            .stroke(Stroke::new(1.0, colors.border))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(egui::Margin::symmetric(12, 10))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    let star_color = if default_gear.is_some() {
                                        colors.primary.background
                                    } else {
                                        muted
                                    };
                                    ui.add(Icon::Star.size(16.0).color(star_color));
                                    ui.add_space(6.0);

                                    ui.vertical(|ui| {
                                        if let Some(gear) = &default_gear {
                                            ui.horizontal(|ui| {
                                                ui.add(
                                                    Label::new(gear.name.as_str())
                                                        .font(TextRole::Title)
                                                        .text_size(13.5),
                                                );
                                                ui.add(
                                                    Tag::info(gear.display_type()).small(),
                                                );
                                            });
                                            let mut details: Vec<String> = Vec::new();
                                            let bm = gear.brand_model();
                                            if bm != "—" {
                                                details.push(bm);
                                            }
                                            if let Some(d) = gear.distance_m {
                                                details.push(format!(
                                                    "{} logged",
                                                    fit::format_distance(Some(d), imperial)
                                                ));
                                            }
                                            let sub = if details.is_empty() {
                                                "Default Garmin Connect gear for uploads".to_owned()
                                            } else {
                                                format!(
                                                    "Default gear · {}",
                                                    details.join(" · ")
                                                )
                                            };
                                            ui.add(
                                                Label::new(sub)
                                                    .font(TextRole::Caption)
                                                    .color(muted),
                                            );
                                        } else {
                                            ui.add(
                                                Label::new("No default Garmin gear selected")
                                                    .font(TextRole::Title)
                                                    .text_size(13.5),
                                            );
                                            ui.add(
                                                Label::new(
                                                    "Choose a default bike or unicycle in Gear to auto-assign it on upload.",
                                                )
                                                .font(TextRole::Caption)
                                                .color(muted),
                                            );
                                        }
                                    });

                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if ui
                                                .add(
                                                    Button::new(if default_gear.is_some() {
                                                        "Change Gear"
                                                    } else {
                                                        "Choose Gear"
                                                    })
                                                    .icon(ui_icon(Icon::Star))
                                                    .small(),
                                                )
                                                .clicked()
                                            {
                                                trigger_manage_gear = true;
                                            }
                                            if default_gear.is_some()
                                                && ui
                                                    .add(
                                                        Button::icon_only(ui_icon(Icon::X))
                                                            .small()
                                                            .tooltip("Clear default Garmin gear"),
                                                    )
                                                    .clicked()
                                            {
                                                trigger_clear_default = true;
                                            }
                                        },
                                    );
                                });
                            });

                        if trigger_clear_default {
                            app.settings.default_garmin_gear_id = None;
                            settings_changed = true;
                        }
                        if trigger_manage_gear {
                            app.gear_platform = GearPlatform::Garmin;
                            app.navigate_to(ActiveTab::Gear);
                        }
                    }
                    AuthState::Checking | AuthState::SigningIn => {
                        ui.horizontal(|ui| {
                            ui.add(Avatar::new().large());
                            ui.add_space(8.0);
                            ui.add(Progress::new().small());
                            let label = if matches!(auth_state, AuthState::SigningIn) {
                                "Signing in to Garmin Connect…"
                            } else {
                                "Checking Garmin Connect session…"
                            };
                            ui.add(Label::new(label).color(muted));
                        });
                    }
                    AuthState::SignedOut => {
                        ui.horizontal(|ui| {
                            ui.add(Avatar::new().large());
                            ui.add_space(8.0);
                            ui.vertical(|ui| {
                                ui.add(Tag::warning("Not signed in").small());
                                ui.add(
                                    Label::new("Sign in to upload activities to Garmin Connect.")
                                        .font(TextRole::Caption)
                                        .color(muted),
                                );
                            });
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui
                                        .add(
                                            Button::primary("Sign In")
                                                .icon(ui_icon(Icon::Lock))
                                                .small(),
                                        )
                                        .clicked()
                                    {
                                        app.open_login_dialog();
                                    }
                                },
                            );
                        });
                    }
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

            // -----------------------------------------------------------------
            // 4. Strava Direct Sync (API v3)
            // -----------------------------------------------------------------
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
                    StravaAuthState::Disconnected {
                        has_secret: true,
                        ..
                    } | StravaAuthState::Connected { .. }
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
                        Label::new(
                            "Stored privately (0600) in ~/.local/state/edgesync/strava_tokens.json",
                        )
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
                        .map(|b| b.name.clone())
                        .unwrap_or_else(|| "None".to_owned());
                    ui.horizontal(|ui| {
                        ui.add(
                            Label::new(format!("Default Strava bike: {default_bike}"))
                                .font(TextRole::Caption)
                                .color(muted),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add(
                                    Button::new("Manage Strava Gear")
                                        .icon(ui_icon(Icon::Star))
                                        .small(),
                                )
                                .clicked()
                            {
                                app.gear_platform = GearPlatform::Strava;
                                app.navigate_to(ActiveTab::Gear);
                            }
                        });
                    });
                }
            });

            ui.add_space(14.0);

            // -----------------------------------------------------------------
            // 5. Local Backup Archive
            // -----------------------------------------------------------------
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
                ui.add(
                    Label::new("Archive folder (leave blank for default)").font(TextRole::Caption),
                );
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

            // -----------------------------------------------------------------
            // 6. Activity Defaults & Templates
            // -----------------------------------------------------------------
            GroupBox::new()
                .title("Activity Defaults & Templates")
                .show(ui, |ui| {
                ui.add(Label::new("Default title template (optional)").font(TextRole::Caption));
                ui.add(
                    Label::new(
                        "Applied automatically to untitled activities. Tokens: {time_of_day}, {sport}, {day}, {date}, {distance}. Leave blank to keep Garmin's default title.",
                    )
                    .font(TextRole::Caption)
                    .color(muted),
                );
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui
                        .add(
                            Input::new(&mut app.settings.default_title_template)
                                .placeholder("{time_of_day} {sport}")
                                .width(340.0),
                        )
                        .changed()
                    {
                        settings_changed = true;
                    }
                    if !app.settings.default_title_template.is_empty()
                        && ui
                            .add(Button::new("Clear").icon(ui_icon(Icon::X)).small())
                            .clicked()
                    {
                        app.settings.default_title_template.clear();
                        settings_changed = true;
                    }
                });
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(5.0, 4.0);
                    for &(tpl, _) in TITLE_TEMPLATE_PRESETS {
                        if ui.add(Button::new(tpl).xsmall()).clicked() {
                            app.settings.default_title_template = tpl.to_owned();
                            settings_changed = true;
                        }
                    }
                });
                if !app.settings.default_title_template.trim().is_empty() {
                    let preview = workflows::render_title_template(
                        &app.settings.default_title_template,
                        Some(chrono::Utc::now()),
                        Some(28_400.0),
                        app.settings_sport_rule,
                        app.settings.imperial_units,
                    );
                    if !preview.is_empty() {
                        ui.add_space(3.0);
                        ui.add(
                            Label::new(format!("Preview: {preview}"))
                                .font(TextRole::Caption)
                                .color(muted),
                        );
                    }
                }

                ui.add_space(12.0);
                ui.add(Separator::horizontal());
                ui.add_space(10.0);

                ui.add(Label::new("Per-sport equipment & flag defaults").font(TextRole::Caption));
                ui.add(
                    Label::new(
                        "Assign default gear or flags for specific activity types (e.g., KH36 for Distance Unicycling, MUni for Mountain Unicycling). Switching Activity Type in the editor applies these rules automatically.",
                    )
                    .font(TextRole::Caption)
                    .color(muted),
                );
                ui.add_space(6.0);

                let mut active_sport = app.settings_sport_rule;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let preview_side = 32.0;
                    let (icon_rect, _) = ui
                        .allocate_exact_size(egui::Vec2::splat(preview_side), egui::Sense::hover());
                    ui.painter().rect(
                        icon_rect,
                        CornerRadius::same(6),
                        colors.secondary.background.gamma_multiply(0.5),
                        Stroke::new(1.0, colors.border),
                        StrokeKind::Inside,
                    );
                    let glyph_rect =
                        egui::Rect::from_center_size(icon_rect.center(), egui::Vec2::splat(18.0));
                    activity_icon(active_sport)
                        .tint(colors.primary.background)
                        .paint_at(ui, glyph_rect);

                    let mut sport_picker =
                        Picker::new("settings-per-sport-picker", &mut active_sport)
                            .searchable(true)
                            .highlight_matches(true)
                            .search_placeholder("Search activity types…")
                            .width(260.0)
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
                        sport_picker = sport_picker.group(category.label(), options);
                    }
                    if ui.add(sport_picker).changed() {
                        app.settings_sport_rule = active_sport;
                    }
                });

                ui.add_space(8.0);
                let sport_key = app.settings_sport_rule.code().to_owned();
                let mut rule: SportDefaults = app
                    .settings
                    .per_sport_defaults
                    .get(&sport_key)
                    .cloned()
                    .unwrap_or_default();
                let mut rule_changed = false;

                let garmin_gear = app.garmin_gear.clone();
                let strava_bikes = app.strava_bikes.clone();

                egui::Frame::NONE
                    .fill(colors.secondary.background.gamma_multiply(0.35))
                    .stroke(Stroke::new(1.0, colors.border))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(egui::Margin::symmetric(12, 10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.add(
                                    Label::new("Default Garmin Connect equipment")
                                        .font(TextRole::Caption),
                                );
                                ui.add_space(2.0);
                                if garmin_gear.is_empty() {
                                    ui.add(
                                        Label::new("Sign in to Garmin Connect to choose gear.")
                                            .font(TextRole::Caption)
                                            .color(muted),
                                    );
                                } else {
                                    let mut picker = Picker::new(
                                        "settings-sport-garmin-gear",
                                        &mut rule.garmin_gear_id,
                                    )
                                    .searchable(true)
                                    .highlight_matches(true)
                                    .cleanable(true)
                                    .search_placeholder("Search Garmin equipment…")
                                    .placeholder("Use global default")
                                    .width(240.0)
                                    .menu_max_height(220.0)
                                    .entry(PickerOption::new(None, "Use global default"));
                                    for item in garmin_gear.iter().filter(|g| !g.is_retired()) {
                                        picker = picker.entry(PickerOption::new(
                                            Some(item.id.clone()),
                                            item.name.clone(),
                                        ));
                                    }
                                    if ui.add(picker).changed() {
                                        rule_changed = true;
                                    }
                                }
                            });

                            ui.add_space(16.0);

                            ui.vertical(|ui| {
                                ui.add(
                                    Label::new("Default Strava equipment").font(TextRole::Caption),
                                );
                                ui.add_space(2.0);
                                if strava_bikes.is_empty() {
                                    ui.add(
                                        Label::new("Connect Strava to choose equipment.")
                                            .font(TextRole::Caption)
                                            .color(muted),
                                    );
                                } else {
                                    let mut picker = Picker::new(
                                        "settings-sport-strava-gear",
                                        &mut rule.strava_gear_id,
                                    )
                                    .searchable(true)
                                    .highlight_matches(true)
                                    .cleanable(true)
                                    .search_placeholder("Search Strava equipment…")
                                    .placeholder("Use global default")
                                    .width(240.0)
                                    .menu_max_height(220.0)
                                    .entry(PickerOption::new(None, "Use global default"));
                                    for bike in &strava_bikes {
                                        picker = picker.entry(PickerOption::new(
                                            Some(bike.id.clone()),
                                            bike.name.clone(),
                                        ));
                                    }
                                    if ui.add(picker).changed() {
                                        rule_changed = true;
                                    }
                                }
                            });
                        });

                        ui.add_space(8.0);
                        let mut sport_tpl = rule.title_template.clone().unwrap_or_default();
                        ui.add(
                            Label::new("Title template override for this activity type (optional)")
                                .font(TextRole::Caption),
                        );
                        ui.add_space(2.0);
                        if ui
                            .add(
                                Input::new(&mut sport_tpl)
                                    .placeholder("Inherit global title template")
                                    .width(340.0),
                            )
                            .changed()
                        {
                            rule.title_template = if sport_tpl.trim().is_empty() {
                                None
                            } else {
                                Some(sport_tpl)
                            };
                            rule_changed = true;
                        }

                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            if ui
                                .add(Toggle::new(&mut rule.commute, "Default to Commute").small())
                                .changed()
                            {
                                rule_changed = true;
                            }
                            ui.add_space(16.0);
                            if ui
                                .add(
                                    Toggle::new(&mut rule.trainer, "Default to Indoor Trainer")
                                        .small(),
                                )
                                .changed()
                            {
                                rule_changed = true;
                            }
                        });
                    });

                if rule_changed {
                    if rule.is_empty() {
                        app.settings.per_sport_defaults.remove(&sport_key);
                    } else {
                        app.settings.per_sport_defaults.insert(sport_key, rule);
                    }
                    settings_changed = true;
                }

                // Compact summary of all configured per-sport rules
                if !app.settings.per_sport_defaults.is_empty() {
                    ui.add_space(8.0);
                    ui.add(Label::new("Configured per-sport rules").font(TextRole::Caption));
                    ui.add_space(4.0);
                    let configured: Vec<(String, SportDefaults)> = app
                        .settings
                        .per_sport_defaults
                        .iter()
                        .map(|(k, v)| (k.clone(), v.clone()))
                        .collect();
                    let mut remove_key: Option<String> = None;
                    for (code, cfg) in configured {
                        let kind = ActivityIcon::from_code(&code)
                            .unwrap_or(ActivityIcon::RoadCycling);
                        let mut parts: Vec<String> = Vec::new();
                        if let Some(gid) = &cfg.garmin_gear_id {
                            let name = garmin_gear
                                .iter()
                                .find(|g| g.id == *gid)
                                .map(|g| g.name.as_str())
                                .unwrap_or(gid.as_str());
                            parts.push(format!("Garmin: {name}"));
                        }
                        if let Some(sid) = &cfg.strava_gear_id {
                            let name = strava_bikes
                                .iter()
                                .find(|b| b.id == *sid)
                                .map(|b| b.name.as_str())
                                .unwrap_or(sid.as_str());
                            parts.push(format!("Strava: {name}"));
                        }
                        if let Some(tpl) = &cfg.title_template {
                            parts.push(format!("Title: \"{tpl}\""));
                        }
                        if cfg.commute {
                            parts.push("Commute".to_owned());
                        }
                        if cfg.trainer {
                            parts.push("Trainer".to_owned());
                        }
                        ui.horizontal(|ui| {
                            ui.add(
                                activity_icon(kind)
                                    .fit_to_exact_size(egui::Vec2::splat(14.0))
                                    .tint(colors.primary.background),
                            );
                            ui.add(Label::new(kind.label()).font(TextRole::Caption));
                            ui.add(
                                Label::new(parts.join(" · "))
                                    .font(TextRole::Caption)
                                    .color(muted),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui
                                        .add(
                                            Button::icon_only(ui_icon(Icon::X))
                                                .xsmall()
                                                .tooltip("Remove rule"),
                                        )
                                        .clicked()
                                    {
                                        remove_key = Some(code.clone());
                                    }
                                    if ui.add(Button::new("Edit").xsmall()).clicked() {
                                        app.settings_sport_rule = kind;
                                    }
                                },
                            );
                        });
                    }
                    if let Some(k) = remove_key {
                        app.settings.per_sport_defaults.remove(&k);
                        settings_changed = true;
                    }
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

struct AvatarCornerBadge;

impl BadgeStyle for AvatarCornerBadge {
    fn paint(&self, ui: &egui::Ui, badge: &BadgeConfiguration<'_>) {
        let ring = tokens(ui.ctx()).colors.group_box.background;
        let rect = badge.rect;
        badge.painter().rect(
            rect,
            CornerRadius::from(rect.height() / 2.0),
            badge.color,
            Stroke::new(1.5, ring),
            StrokeKind::Outside,
        );
        badge.paint_content(ui, badge.ink());
    }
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
            None => {
                if !open {
                    app.garmin_disable_confirm_step = 0;
                }
            }
        }
    } else if app.garmin_disable_confirm_step == 2 {
        let mut open = true;
        let resp = AlertDialog::new("disable-garmin-confirm-2")
            .icon(ui_icon(Icon::TriangleAlert))
            .title("Confirm disabling Garmin Connect sync (2 of 2)")
            .description(
                "Activities synced while Garmin Connect is disabled will NOT be uploaded to your \
                 Garmin account, and EdgeSync will remind you on startup. Disable Garmin Connect sync?",
            )
            .confirm()
            .destructive()
            .ok_text("Disable Garmin Sync")
            .cancel_text("Keep Enabled")
            .centered()
            .show(ctx, &mut open);

        match resp.action {
            Some(AlertDialogAction::Ok) => {
                app.confirm_disable_garmin_sync();
            }
            Some(AlertDialogAction::Cancel) => {
                app.garmin_disable_confirm_step = 0;
            }
            None => {
                if !open {
                    app.garmin_disable_confirm_step = 0;
                }
            }
        }
    }
}
