//! Core EdgeSync application state, background orchestration, system tray,
//! desktop notifications, and `fastframe-shell::Resident` lifecycle.

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use fastframe_dirs::Dirs;
use fastframe_file::Writer;
use fastframe_notifications::{
    App as NotifyApp, Client as NotifyClient, Event as NotifyEvent, Notification, Sound,
};
use fastframe_shell::{Closed, Headless, Resident, Waker};
use fastframe_tray::{Config as TrayConfig, Event as TrayEvent, MenuItem, Tray};
use fastframe_ui::TableState;

use crate::device::{self, DeviceState};
use crate::fit::ActivityFile;
use crate::icon;
use crate::ledger::{AppSettings, GearItem, RideMetadata, SyncLedger, SyncSource};
use crate::onepassword::{self, OpCandidate, OpCredentials, OpLookupResult};
use crate::theme::{APP_SLUG, ThemeManager};
use crate::ui;
use crate::uploader::{self, UploadItem, WorkerCommand, WorkerEvent, WorkerHandle};

/// How often to scan for USB device changes while the window is open.
const POLL_INTERVAL_VISIBLE: Duration = Duration::from_secs(2);
/// How often to scan for USB device changes while hidden in the tray.
const POLL_INTERVAL_HIDDEN: Duration = Duration::from_secs(4);

/// Top-level navigation tab.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ActiveTab {
    #[default]
    Rides,
    Settings,
}

/// Garmin Connect authentication state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AuthState {
    Checking,
    SignedOut,
    SigningIn,
    SignedIn { display_name: String },
}

/// Strava API v3 OAuth state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StravaAuthState {
    Checking,
    NotConfigured,
    Disconnected { client_id: String, has_secret: bool },
    Connecting { auth_url: Option<String> },
    Connected { athlete_name: String },
}

/// Visual tone for the top feedback banner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BannerKind {
    Info,
    Success,
    Warning,
    Error,
}

/// Dismissible status banner displayed above the main view.
#[derive(Clone, Debug)]
pub struct Banner {
    pub kind: BannerKind,
    pub title: String,
    pub message: String,
}

/// Per-ride upload state shown in the table.
#[derive(Clone, Debug)]
pub enum RideUploadStatus {
    New,
    Uploading,
    Synced(SyncSource),
    Partial { garmin: bool, strava: bool },
    Failed(String),
}

/// Active batch upload progress.
#[derive(Clone, Debug)]
pub struct SyncProgress {
    pub current_sha256: String,
    pub current_filename: String,
    pub current_index: usize,
    pub completed: usize,
    pub total: usize,
}

/// External signals delivered from the single-instance socket or notification clicks.
#[derive(Debug)]
pub enum ExternalCommand {
    Show,
    ReloadThemes,
}

/// Persistent application state owned by `fastframe_shell::Shell`.
pub struct EdgeSyncApp {
    dirs: Dirs,
    writer: Writer,
    waker: Waker,
    pub settings: AppSettings,
    pub ledger: SyncLedger,
    pub themes: ThemeManager,
    worker: WorkerHandle,

    tray: Option<Tray>,
    notifications: Option<NotifyClient>,
    ext_rx: Receiver<ExternalCommand>,
    ext_tx: Sender<ExternalCommand>,

    // Device & activity state
    pub device_state: DeviceState,
    pub activities: Vec<ActivityFile>,
    last_poll: Instant,
    auto_synced_for_device: Option<PathBuf>,
    auto_reconciled_on_launch: bool,

    // Auth & dialogs
    pub auth_state: AuthState,
    pub show_login_dialog: bool,
    pub login_email: String,
    pub login_password: String,
    pub login_error: Option<String>,
    pub show_mfa_dialog: bool,
    pub mfa_code: String,
    pub mfa_error: Option<String>,

    // Strava API v3 & gear lists
    pub strava_state: StravaAuthState,
    pub strava_client_id_input: String,
    pub strava_client_secret_input: String,
    pub strava_busy: bool,
    pub strava_error: Option<String>,
    pub strava_bikes: Vec<GearItem>,
    pub garmin_gear: Vec<GearItem>,
    pub garmin_gear_loading: bool,

    // Garmin sync safeguards
    pub show_garmin_disabled_startup_alert: bool,
    pub garmin_disable_confirm_step: u8,

    // Pre-sync ride metadata editor
    pub editing_ride_sha: Option<String>,
    pub editing_metadata: RideMetadata,

    // 1Password integration (transient, never persisted)
    pub op_available: bool,
    pub op_busy: bool,
    pub op_status: Option<String>,
    pub op_candidates: Vec<OpCandidate>,
    pub op_manual_item: String,
    pub op_show_manual_picker: bool,
    pub op_active_item: Option<(String, String, bool)>,
    pub op_otp_busy: bool,

    // Upload & device action state
    pub sync_progress: Option<SyncProgress>,
    pub reconcile_in_progress: bool,
    pub show_mark_all_confirm: bool,
    pub failed_uploads: HashMap<String, String>,
    pub mount_in_progress: bool,
    pub eject_in_progress: bool,

    // UI view state
    pub active_tab: ActiveTab,
    pub search_query: String,
    pub only_unsynced: bool,
    pub selected_rides: BTreeSet<String>,
    pub context_menu_ride_sha: Option<String>,
    pub table_state: TableState,
    pub banner: Option<Banner>,

    // Shell lifecycle flags
    pub quit_requested: bool,
    pub hide_intent: bool,
    pub wants_show: bool,
    window_open: bool,
    settings_dirty: bool,
    tray_status_signature: String,
}

impl EdgeSyncApp {
    /// Creates the application state, starts background workers, system tray, and notifications.
    #[must_use]
    pub fn new(dirs: Dirs, waker: Waker) -> (Self, Sender<ExternalCommand>) {
        let _ = std::fs::create_dir_all(&dirs.config);
        let _ = std::fs::create_dir_all(&dirs.state);

        let settings_path = dirs.config.join("settings.json");
        let ledger_path = dirs.state.join("ledger.json");

        let settings = AppSettings::load(&settings_path);
        let ledger = SyncLedger::load(&ledger_path);
        let writer = Writer::new();

        let themes = ThemeManager::new(
            dirs.config.join("themes"),
            settings.custom_theme.clone(),
            waker.clone(),
        );

        let worker = WorkerHandle::spawn(dirs.state.clone(), waker.clone());
        worker.send(WorkerCommand::CheckStatus);
        worker.send(WorkerCommand::CheckStravaStatus);

        let tray_waker = waker.clone();
        let tray = Tray::spawn(
            TrayConfig {
                id: APP_SLUG,
                title: "EdgeSync".into(),
                icon: icon::app_icon_rgba,
                template_icon: Some(icon::tray_template_rgba),
                themed_icon: true,
                menu: vec![
                    MenuItem::action("show", "Show / Hide EdgeSync"),
                    MenuItem::Separator,
                    MenuItem::action("status", "No Garmin Edge connected").enabled(false),
                    MenuItem::action("sync", "Sync New Activities").enabled(false),
                    MenuItem::action("eject", "Safe Eject").enabled(false),
                    MenuItem::Separator,
                    MenuItem::action("quit", "Quit"),
                ],
            },
            move || tray_waker.wake(),
        );

        let logo_png = icon::app_icon_png(128);
        let notifications = NotifyClient::new(
            NotifyApp::new("dev.edgesync.EdgeSync", "EdgeSync")
                .desktop_entry(APP_SLUG)
                .icon(APP_SLUG)
                .logo(&logo_png, icon::BRAND_RGB),
        )
        .ok();

        let (ext_tx, ext_rx) = mpsc::channel();

        let show_garmin_disabled_startup_alert = !settings.sync_garmin_enabled;

        let mut app = Self {
            dirs,
            writer,
            waker,
            settings,
            ledger,
            themes,
            worker,
            tray,
            notifications,
            ext_rx,
            ext_tx: ext_tx.clone(),
            device_state: DeviceState::Disconnected,
            activities: Vec::new(),
            last_poll: Instant::now() - POLL_INTERVAL_VISIBLE,
            auto_synced_for_device: None,
            auto_reconciled_on_launch: false,
            auth_state: AuthState::Checking,
            show_login_dialog: false,
            login_email: String::new(),
            login_password: String::new(),
            login_error: None,
            show_mfa_dialog: false,
            mfa_code: String::new(),
            mfa_error: None,
            strava_state: StravaAuthState::Checking,
            strava_client_id_input: String::new(),
            strava_client_secret_input: String::new(),
            strava_busy: false,
            strava_error: None,
            strava_bikes: Vec::new(),
            garmin_gear: Vec::new(),
            garmin_gear_loading: false,
            show_garmin_disabled_startup_alert,
            garmin_disable_confirm_step: 0,
            editing_ride_sha: None,
            editing_metadata: RideMetadata::default(),
            op_available: onepassword::is_op_available(),
            op_busy: false,
            op_status: None,
            op_candidates: Vec::new(),
            op_manual_item: String::new(),
            op_show_manual_picker: false,
            op_active_item: None,
            op_otp_busy: false,
            sync_progress: None,
            reconcile_in_progress: false,
            show_mark_all_confirm: false,
            failed_uploads: HashMap::new(),
            mount_in_progress: false,
            eject_in_progress: false,
            active_tab: ActiveTab::Rides,
            search_query: String::new(),
            only_unsynced: false,
            selected_rides: BTreeSet::new(),
            context_menu_ride_sha: None,
            table_state: TableState::default(),
            banner: None,
            quit_requested: false,
            hide_intent: false,
            wants_show: false,
            window_open: false,
            settings_dirty: false,
            tray_status_signature: String::new(),
        };

        app.poll_device_now();
        (app, ext_tx)
    }

    /// Called when a new native window is created.
    pub fn attach_window(&mut self, ctx: &egui::Context) {
        self.window_open = true;
        self.wants_show = false;
        self.hide_intent = false;
        self.themes.reset_window();
        if let Some(tray) = &mut self.tray {
            tray.attach();
        }
        self.themes
            .sync_to_ctx(ctx, self.settings.custom_theme.as_deref());
    }

    /// Whether closing the window should hide to the system tray instead of quitting.
    #[must_use]
    pub fn hides_to_tray(&self) -> bool {
        self.settings.minimize_to_tray && self.tray.as_ref().is_some_and(Tray::is_shown)
    }

    /// Whether Garmin Connect sync is enabled and authenticated.
    #[must_use]
    pub fn is_garmin_ready(&self) -> bool {
        self.settings.sync_garmin_enabled && matches!(self.auth_state, AuthState::SignedIn { .. })
    }

    /// Whether direct Strava sync is enabled and authenticated.
    #[must_use]
    pub fn is_strava_ready(&self) -> bool {
        self.settings.sync_strava_enabled
            && matches!(self.strava_state, StravaAuthState::Connected { .. })
    }

    /// Whether at least one enabled sync destination is authenticated and ready to receive uploads.
    #[must_use]
    pub fn has_ready_sync_destination(&self) -> bool {
        self.is_garmin_ready() || self.is_strava_ready()
    }

    /// Whether a ride still needs to be synced to at least one enabled destination.
    #[must_use]
    pub fn is_ride_unsynced(&self, sha256: &str) -> bool {
        !self.ledger.is_synced_for(
            sha256,
            self.settings.sync_garmin_enabled,
            self.settings.sync_strava_enabled,
        )
    }

    /// Number of `.fit` rides on the connected device not yet synced to all enabled destinations.
    #[must_use]
    pub fn unsynced_count(&self) -> usize {
        self.activities
            .iter()
            .filter(|r| self.is_ride_unsynced(&r.sha256))
            .count()
    }

    /// Resolves the display status of a single ride by SHA-256 hash.
    #[must_use]
    pub fn ride_status(&self, sha256: &str) -> RideUploadStatus {
        if let Some(prog) = &self.sync_progress
            && prog.current_sha256 == sha256
        {
            return RideUploadStatus::Uploading;
        }
        if let Some(err) = self.failed_uploads.get(sha256) {
            return RideUploadStatus::Failed(err.clone());
        }
        let garmin_entry = self.ledger.get(sha256);
        let strava_entry = self.ledger.get_strava(sha256);
        if self.ledger.is_synced_for(
            sha256,
            self.settings.sync_garmin_enabled,
            self.settings.sync_strava_enabled,
        ) {
            let source = garmin_entry
                .map(crate::ledger::SyncedEntry::effective_source)
                .or_else(|| strava_entry.map(crate::ledger::SyncedEntry::effective_source))
                .unwrap_or(SyncSource::Uploaded);
            return RideUploadStatus::Synced(source);
        }
        if garmin_entry.is_some() || strava_entry.is_some() {
            return RideUploadStatus::Partial {
                garmin: garmin_entry.is_some(),
                strava: strava_entry.is_some(),
            };
        }
        RideUploadStatus::New
    }

    /// Returns the effective pre-sync metadata for a ride (draft merged with default gear IDs).
    #[must_use]
    pub fn effective_metadata(&self, sha256: &str) -> RideMetadata {
        let mut meta = self.ledger.get_draft(sha256).cloned().unwrap_or_default();
        if meta.garmin_gear_id.is_none() {
            meta.garmin_gear_id = self.settings.default_garmin_gear_id.clone();
        }
        if meta.strava_gear_id.is_none() {
            meta.strava_gear_id = self.settings.default_strava_gear_id.clone();
        }
        meta
    }

    /// Per-frame logic executed both for visible windows (in `eframe::App::logic`) and
    /// headless ticks (in `Resident::headless_frame`).
    pub fn tick(&mut self, ctx: &egui::Context) {
        // 1. Handle external commands (single-instance `show` / `reload-themes` or notification click)
        let mut ext_cmds = Vec::new();
        while let Ok(cmd) = self.ext_rx.try_recv() {
            ext_cmds.push(cmd);
        }
        for cmd in ext_cmds {
            match cmd {
                ExternalCommand::Show => self.request_show_window(ctx),
                ExternalCommand::ReloadThemes => {
                    self.themes.reload(self.settings.custom_theme.clone());
                }
            }
        }

        // 2. Poll live Omarchy / custom themes
        self.themes.poll(self.settings.custom_theme.clone());
        if self.window_open {
            self.themes
                .sync_to_ctx(ctx, self.settings.custom_theme.as_deref());
        }

        // 3. Handle tray menu events
        let tray_events: Vec<TrayEvent> = self.tray.as_ref().map(Tray::events).unwrap_or_default();
        for event in tray_events {
            match event {
                TrayEvent::Toggle | TrayEvent::Menu("show") => {
                    if self.window_open {
                        if self.hides_to_tray() {
                            self.hide_intent = true;
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    } else {
                        self.wants_show = true;
                    }
                }
                TrayEvent::Show => self.request_show_window(ctx),
                TrayEvent::Menu("sync") => self.sync_unsynced_rides(),
                TrayEvent::Menu("eject") => self.eject_current_device(),
                TrayEvent::Menu("quit") => {
                    self.quit_requested = true;
                    if self.window_open {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                }
                _ => {}
            }
        }

        // 4. Process worker events (auth, MFA, uploads, mount/eject)
        for event in self.worker.drain_events() {
            self.handle_worker_event(event);
        }

        // 5. Periodic USB device scan
        let interval = if self.window_open {
            POLL_INTERVAL_VISIBLE
        } else {
            POLL_INTERVAL_HIDDEN
        };
        if self.last_poll.elapsed() >= interval {
            self.poll_device_now();
        }
        if self.window_open {
            ctx.request_repaint_after(POLL_INTERVAL_VISIBLE);
        }

        // 6. Keep tray status menu & tooltip up to date
        self.refresh_tray();

        // 7. Flush deferred settings saves
        if self.settings_dirty {
            self.settings_dirty = false;
            self.save_settings();
        }
    }

    /// Window frame logic hook (close-to-tray, remembered geometry, zoom).
    pub fn window_logic(&mut self, ctx: &egui::Context) {
        if ctx.input(|input| input.viewport().close_requested())
            && !self.quit_requested
            && self.hides_to_tray()
        {
            self.hide_intent = true;
        }

        let mut geom: fastframe_shell::window::Geometry = self.settings.geometry.into();
        if geom.remember(ctx) {
            self.settings.geometry = geom.into();
            self.settings_dirty = true;
        }
        if let Some(zoom) = fastframe_shell::window::keep_zoom(ctx, self.settings.zoom) {
            self.settings.zoom = zoom;
            self.settings_dirty = true;
        }

        self.tick(ctx);
    }

    /// Draws the main window content.
    pub fn draw_ui(&mut self, ui_ctx: &mut egui::Ui) {
        ui::draw(self, ui_ctx);
    }

    /// Triggers a non-blocking background scan for a Garmin Edge device and its activities.
    pub fn poll_device_now(&mut self) {
        self.last_poll = Instant::now();
        let custom = self.settings.custom_device_path().map(PathBuf::from);
        self.worker.scan_device_async(custom);
    }

    fn apply_device_scan(&mut self, next: DeviceState, activities: Vec<ActivityFile>) {
        let prev = self.device_state.clone();

        match &next {
            DeviceState::Connected(dev) => {
                self.activities = activities;
                // Keep selection clean if files disappeared
                let valid: BTreeSet<&str> =
                    self.activities.iter().map(|r| r.sha256.as_str()).collect();
                self.selected_rides
                    .retain(|sha| valid.contains(sha.as_str()));

                let newly_connected = !matches!(&prev, DeviceState::Connected(old) if old.mount_point == dev.mount_point);
                if newly_connected {
                    self.on_device_connected(dev.clone());
                } else if self.settings.auto_sync
                    && self.auto_synced_for_device.as_deref() != Some(&dev.mount_point)
                    && self.has_ready_sync_destination()
                    && self.sync_progress.is_none()
                    && self.unsynced_count() > 0
                {
                    self.auto_synced_for_device = Some(dev.mount_point.clone());
                    self.sync_unsynced_rides();
                }
            }
            DeviceState::Unmounted { model, label, .. } => {
                self.activities.clear();
                self.selected_rides.clear();
                self.auto_synced_for_device = None;
                let newly_unmounted = !matches!(prev, DeviceState::Unmounted { .. });
                if newly_unmounted && !self.mount_in_progress && self.settings.notify_on_connect {
                    self.send_notification(
                        "device-unmounted",
                        &format!("{model} plugged in"),
                        &format!("{label} detected — open EdgeSync to mount and sync."),
                    );
                }
            }
            DeviceState::Disconnected => {
                self.activities.clear();
                self.selected_rides.clear();
                self.auto_synced_for_device = None;
            }
        }

        self.device_state = next;
        self.maybe_auto_reconcile_on_launch();
    }

    fn maybe_auto_reconcile_on_launch(&mut self) {
        if !self.settings.auto_reconcile_on_launch
            || !self.settings.sync_garmin_enabled
            || self.auto_reconciled_on_launch
            || self.reconcile_in_progress
            || self.sync_progress.is_some()
        {
            return;
        }
        if matches!(self.device_state, DeviceState::Connected(_))
            && matches!(self.auth_state, AuthState::SignedIn { .. })
        {
            self.auto_reconciled_on_launch = true;
            if self
                .activities
                .iter()
                .any(|r| !self.ledger.is_synced(&r.sha256))
            {
                self.reconcile_with_garmin();
            }
        }
    }

    fn on_device_connected(&mut self, dev: device::MountedDevice) {
        let unsynced = self.unsynced_count();
        if self.settings.auto_sync
            && self.has_ready_sync_destination()
            && unsynced > 0
            && self.sync_progress.is_none()
        {
            self.auto_synced_for_device = Some(dev.mount_point.clone());
            self.set_banner(
                BannerKind::Info,
                "Auto-Syncing Activities",
                format!(
                    "{} connected — uploading {unsynced} new activity/activities…",
                    dev.name
                ),
            );
            self.sync_unsynced_rides();
            return;
        }

        if self.settings.notify_on_connect {
            let body = if unsynced > 0 {
                format!("{unsynced} new activity/activities ready to sync.")
            } else {
                "Connected — all activities are already synced.".to_owned()
            };
            self.send_notification("device-connected", &dev.display_title(), &body);
        }
    }

    fn handle_worker_event(&mut self, event: WorkerEvent) {
        match event {
            WorkerEvent::AuthStatus {
                authenticated,
                display_name,
                error,
            } => {
                if authenticated {
                    self.auth_state = AuthState::SignedIn {
                        display_name: display_name.unwrap_or_else(|| "Garmin Connect".to_owned()),
                    };
                    self.refresh_garmin_gear();
                    self.maybe_auto_reconcile_on_launch();
                } else {
                    self.auth_state = AuthState::SignedOut;
                    if let Some(err) = error
                        && err.contains("Could not launch `uv`")
                    {
                        self.set_banner(BannerKind::Error, "Missing Dependency", err);
                    }
                }
            }
            WorkerEvent::LoginFinished {
                ok,
                display_name,
                error,
            } => {
                self.show_mfa_dialog = false;
                self.mfa_code.clear();
                self.mfa_error = None;
                self.op_otp_busy = false;
                self.login_password.clear();
                if ok {
                    let name = display_name.unwrap_or_else(|| "Garmin Connect".to_owned());
                    self.auth_state = AuthState::SignedIn {
                        display_name: name.clone(),
                    };
                    self.show_login_dialog = false;
                    self.login_error = None;
                    self.op_status = None;
                    self.op_candidates.clear();
                    self.op_active_item = None;
                    self.set_banner(
                        BannerKind::Success,
                        "Signed In",
                        format!("Connected to Garmin Connect as {name}."),
                    );
                    self.refresh_garmin_gear();
                    self.maybe_auto_reconcile_on_launch();
                } else {
                    self.auth_state = AuthState::SignedOut;
                    self.login_error =
                        Some(error.unwrap_or_else(|| {
                            "Sign-in failed. Check your credentials.".to_owned()
                        }));
                }
            }
            WorkerEvent::MfaRequired => {
                self.mfa_code.clear();
                self.mfa_error = None;
                self.op_otp_busy = false;
                self.show_mfa_dialog = true;
            }
            WorkerEvent::LogoutFinished { ok, error } => {
                if ok {
                    self.auth_state = AuthState::SignedOut;
                    self.garmin_gear.clear();
                    self.garmin_gear_loading = false;
                    self.set_banner(
                        BannerKind::Info,
                        "Signed Out",
                        "Local Garmin Connect session tokens were cleared.",
                    );
                } else if let Some(err) = error {
                    self.set_banner(BannerKind::Error, "Sign Out Failed", err);
                }
            }
            WorkerEvent::UploadStarted {
                sha256,
                filename,
                index,
                total,
            } => {
                self.failed_uploads.remove(&sha256);
                let completed = self
                    .sync_progress
                    .as_ref()
                    .map(|p| p.completed)
                    .unwrap_or(0);
                self.sync_progress = Some(SyncProgress {
                    current_sha256: sha256,
                    current_filename: filename,
                    current_index: index,
                    completed,
                    total,
                });
            }
            WorkerEvent::UploadFinished {
                sha256,
                filename,
                garmin,
                strava,
            } => {
                if let Some(prog) = &mut self.sync_progress {
                    prog.completed += 1;
                }
                let mut ledger_changed = false;
                let mut errors: Vec<String> = Vec::new();
                let mut warnings: Vec<String> = Vec::new();

                if let Some(res) = garmin {
                    match res {
                        Ok(success) => {
                            if let Some(warn) = success.warning {
                                warnings.push(format!("Garmin: {warn}"));
                            }
                            self.ledger.record(
                                sha256.clone(),
                                filename.clone(),
                                success.activity_id,
                                success.duplicate,
                            );
                            ledger_changed = true;
                        }
                        Err(err) => errors.push(format!("Garmin: {err}")),
                    }
                }
                if let Some(res) = strava {
                    match res {
                        Ok(success) => {
                            if let Some(warn) = success.warning {
                                warnings.push(format!("Strava: {warn}"));
                            }
                            let source = if success.duplicate {
                                SyncSource::Duplicate
                            } else {
                                SyncSource::Uploaded
                            };
                            self.ledger.record_strava(
                                sha256.clone(),
                                filename.clone(),
                                success.activity_id,
                                source,
                            );
                            ledger_changed = true;
                        }
                        Err(err) => errors.push(format!("Strava: {err}")),
                    }
                }

                if ledger_changed {
                    self.save_ledger();
                }
                if errors.is_empty() {
                    self.failed_uploads.remove(&sha256);
                    self.selected_rides.remove(&sha256);
                    if !warnings.is_empty() {
                        self.set_banner(
                            BannerKind::Warning,
                            "Uploaded with Metadata Warning",
                            format!("{filename}: {}", warnings.join(" | ")),
                        );
                    }
                } else {
                    self.failed_uploads.insert(sha256, errors.join(" | "));
                }
            }
            WorkerEvent::BatchFinished {
                uploaded,
                duplicates,
                failed,
            } => {
                self.sync_progress = None;
                let summary = match (uploaded, duplicates, failed) {
                    (u, 0, 0) => format!("Uploaded {u} destination upload(s) successfully."),
                    (u, d, 0) => format!("Uploaded {u} ({d} already existed remotely)."),
                    (u, d, f) => {
                        format!("Sync finished: {u} uploaded, {d} duplicate(s), {f} failed.")
                    }
                };
                let (kind, title) = if failed > 0 {
                    (BannerKind::Warning, "Sync Finished with Errors")
                } else {
                    (BannerKind::Success, "Sync Complete")
                };
                self.set_banner(kind, title, summary.clone());

                if self.settings.notify_on_connect {
                    self.send_notification("sync-complete", title, &summary);
                }
            }
            WorkerEvent::GarminGearLoaded(result) => {
                self.garmin_gear_loading = false;
                if let Ok(items) = result {
                    self.garmin_gear = items;
                }
            }
            WorkerEvent::StravaStatus {
                configured,
                authenticated,
                client_id,
                has_secret,
                athlete_name,
                bikes,
                error,
            } => {
                self.strava_busy = false;
                if !client_id.is_empty() && self.strava_client_id_input.is_empty() {
                    self.strava_client_id_input = client_id.clone();
                }
                if !bikes.is_empty() {
                    self.strava_bikes = bikes;
                }
                self.strava_error = error;
                if authenticated {
                    self.strava_state = StravaAuthState::Connected {
                        athlete_name: athlete_name.unwrap_or_else(|| "Strava".to_owned()),
                    };
                } else if configured {
                    self.strava_state = StravaAuthState::Disconnected {
                        client_id,
                        has_secret,
                    };
                } else {
                    self.strava_state = StravaAuthState::NotConfigured;
                }
            }
            WorkerEvent::StravaConfigSaved {
                ok,
                configured,
                client_id,
                has_secret,
                error,
            } => {
                self.strava_busy = false;
                if ok {
                    self.strava_client_secret_input.clear();
                    self.strava_error = None;
                    if !matches!(self.strava_state, StravaAuthState::Connected { .. }) {
                        self.strava_state = if configured {
                            StravaAuthState::Disconnected {
                                client_id,
                                has_secret,
                            }
                        } else {
                            StravaAuthState::NotConfigured
                        };
                    }
                    self.set_banner(
                        BannerKind::Success,
                        "Strava Credentials Saved",
                        "Strava Client ID and Secret stored securely in your local state folder.",
                    );
                } else {
                    self.strava_error = error;
                }
            }
            WorkerEvent::StravaAuthUrl(url) => {
                self.strava_state = StravaAuthState::Connecting {
                    auth_url: Some(url),
                };
            }
            WorkerEvent::StravaConnectFinished {
                ok,
                athlete_name,
                bikes,
                error,
            } => {
                self.strava_busy = false;
                if ok {
                    let name = athlete_name.unwrap_or_else(|| "Strava".to_owned());
                    self.strava_state = StravaAuthState::Connected {
                        athlete_name: name.clone(),
                    };
                    self.strava_bikes = bikes;
                    self.strava_error = None;
                    self.set_banner(
                        BannerKind::Success,
                        "Strava Connected",
                        format!("Connected to Strava as {name}."),
                    );
                } else {
                    self.strava_error = error;
                    self.worker.send(WorkerCommand::CheckStravaStatus);
                }
            }
            WorkerEvent::StravaGearLoaded(result) => {
                self.strava_busy = false;
                match result {
                    Ok(bikes) => {
                        let count = bikes.len();
                        self.strava_bikes = bikes;
                        self.strava_error = None;
                        self.set_banner(
                            BannerKind::Success,
                            "Strava Bikes Updated",
                            format!("Loaded {count} bike(s) from your Strava profile."),
                        );
                    }
                    Err(err) => {
                        self.strava_error = Some(err);
                    }
                }
            }
            WorkerEvent::StravaDisconnected(result) => {
                self.strava_busy = false;
                match result {
                    Ok(()) => {
                        self.strava_bikes.clear();
                        self.strava_error = None;
                        self.worker.send(WorkerCommand::CheckStravaStatus);
                        self.set_banner(
                            BannerKind::Info,
                            "Strava Disconnected",
                            "Local Strava OAuth tokens were cleared.",
                        );
                    }
                    Err(err) => {
                        self.strava_error = Some(err);
                    }
                }
            }
            WorkerEvent::ReconcileFinished(result) => {
                self.reconcile_in_progress = false;
                match result {
                    Ok(remotes) => {
                        let mut matched_count = 0usize;
                        for ride in &self.activities {
                            if self.ledger.is_synced(&ride.sha256) {
                                continue;
                            }
                            if let Some(remote) = uploader::match_remote_activity(ride, &remotes) {
                                self.ledger.record_with_source(
                                    ride.sha256.clone(),
                                    ride.filename.clone(),
                                    remote.activity_id.clone(),
                                    SyncSource::Reconciled,
                                );
                                self.selected_rides.remove(&ride.sha256);
                                self.failed_uploads.remove(&ride.sha256);
                                matched_count += 1;
                            }
                        }
                        if matched_count > 0 {
                            self.save_ledger();
                        }
                        let remaining = self.unsynced_count();
                        let msg = if matched_count == 0 {
                            format!(
                                "{} activities checked in date range · {remaining} new remaining.",
                                remotes.len()
                            )
                        } else if remaining == 0 {
                            format!(
                                "{matched_count} matched on Garmin Connect · device is up to date."
                            )
                        } else {
                            format!(
                                "{matched_count} matched on Garmin Connect · {remaining} new remaining."
                            )
                        };
                        self.set_banner(BannerKind::Success, "Reconcile Complete", msg);
                    }
                    Err(err) => {
                        self.set_banner(BannerKind::Error, "Reconcile Failed", err);
                    }
                }
            }
            WorkerEvent::DeviceScanned { state, activities } => {
                self.apply_device_scan(state, activities);
            }
            WorkerEvent::MountFinished(result) => {
                self.mount_in_progress = false;
                match result {
                    Ok(msg) => {
                        self.set_banner(BannerKind::Success, "Device Mounted", msg);
                        self.poll_device_now();
                    }
                    Err(err) => {
                        self.set_banner(BannerKind::Error, "Mount Failed", err);
                    }
                }
            }
            WorkerEvent::EjectFinished(result) => {
                self.eject_in_progress = false;
                match result {
                    Ok(msg) => {
                        self.set_banner(BannerKind::Success, "Safe to Unplug", msg.clone());
                        if self.settings.notify_on_connect {
                            self.send_notification("device-ejected", "Safe to unplug", &msg);
                        }
                        self.poll_device_now();
                    }
                    Err(err) => {
                        self.set_banner(BannerKind::Error, "Eject Failed", err);
                    }
                }
            }
            WorkerEvent::OpLookupFinished(result) => {
                self.op_busy = false;
                match result {
                    Ok(OpLookupResult::Filled(creds)) => self.apply_op_credentials(creds),
                    Ok(OpLookupResult::Multiple(items)) => {
                        self.op_status = Some(format!(
                            "Found {} Garmin items in 1Password — choose one:",
                            items.len()
                        ));
                        self.op_candidates = items;
                        self.op_show_manual_picker = false;
                    }
                    Ok(OpLookupResult::NotFound) => {
                        self.op_candidates.clear();
                        self.op_show_manual_picker = true;
                        self.op_status = Some(
                            "No Garmin Login item auto-detected. Enter a 1Password item name or paste manually."
                                .to_owned(),
                        );
                    }
                    Err(err) => {
                        self.login_error = Some(err);
                    }
                }
            }
            WorkerEvent::OpItemFinished(result) => {
                self.op_busy = false;
                match result {
                    Ok(creds) => self.apply_op_credentials(creds),
                    Err(err) => {
                        self.login_error = Some(err);
                    }
                }
            }
            WorkerEvent::OpOtpFinished(result) => {
                self.op_otp_busy = false;
                match result {
                    Ok(code) => {
                        self.mfa_code = code;
                        self.mfa_error = None;
                    }
                    Err(err) => {
                        self.mfa_error = Some(err);
                    }
                }
            }
        }
    }

    fn apply_op_credentials(&mut self, creds: OpCredentials) {
        self.login_email = creds.username;
        self.login_password = creds.password;
        self.login_error = None;
        self.op_candidates.clear();
        self.op_show_manual_picker = false;
        self.op_active_item = Some((creds.item_id, creds.vault_id, creds.has_otp));
        self.op_status = Some(format!("Filled from 1Password item \"{}\".", creds.title));
    }

    // --- User actions ---

    pub fn open_login_dialog(&mut self) {
        self.login_error = None;
        self.op_status = None;
        self.op_candidates.clear();
        self.op_show_manual_picker = false;
        self.op_available = onepassword::is_op_available();
        self.show_login_dialog = true;
    }

    pub fn fill_from_1password(&mut self) {
        if self.op_busy {
            return;
        }
        self.login_error = None;
        self.op_status = None;
        self.op_busy = true;
        self.worker.op_detect_garmin();
    }

    pub fn fill_from_1password_item(&mut self, item_ref: String, vault_id: Option<String>) {
        if self.op_busy || item_ref.trim().is_empty() {
            return;
        }
        self.login_error = None;
        self.op_busy = true;
        self.worker
            .op_fetch_item(item_ref.trim().to_owned(), vault_id);
    }

    pub fn fill_otp_from_1password(&mut self) {
        if self.op_otp_busy {
            return;
        }
        let Some((item_id, vault_id, _)) = self.op_active_item.clone() else {
            return;
        };
        self.mfa_error = None;
        self.op_otp_busy = true;
        self.worker.op_fetch_otp(item_id, Some(vault_id));
    }

    pub fn paste_into_email(&mut self) {
        match onepassword::read_clipboard_text() {
            Ok(text) => {
                self.login_email = text;
                self.login_error = None;
            }
            Err(err) => self.login_error = Some(err),
        }
    }

    pub fn paste_into_password(&mut self) {
        match onepassword::read_clipboard_text() {
            Ok(text) => {
                self.login_password = text;
                self.login_error = None;
            }
            Err(err) => self.login_error = Some(err),
        }
    }

    pub fn paste_into_mfa(&mut self) {
        match onepassword::read_clipboard_text() {
            Ok(text) => {
                self.mfa_code = text.trim().to_owned();
                self.mfa_error = None;
            }
            Err(err) => self.mfa_error = Some(err),
        }
    }

    pub fn submit_login(&mut self) {
        let email = self.login_email.trim().to_owned();
        let password = self.login_password.clone();
        if email.is_empty() || password.is_empty() {
            return;
        }
        self.login_error = None;
        self.auth_state = AuthState::SigningIn;
        self.worker.send(WorkerCommand::Login { email, password });
    }

    pub fn submit_mfa_code(&mut self) {
        let code = self.mfa_code.trim().to_owned();
        self.show_mfa_dialog = false;
        self.mfa_code.clear();
        self.worker.submit_mfa(Some(code));
    }

    pub fn cancel_mfa(&mut self) {
        self.show_mfa_dialog = false;
        self.mfa_code.clear();
        self.worker.submit_mfa(None);
    }

    pub fn logout(&mut self) {
        self.worker.send(WorkerCommand::Logout);
    }

    pub fn refresh_garmin_gear(&mut self) {
        if self.garmin_gear_loading || !matches!(self.auth_state, AuthState::SignedIn { .. }) {
            return;
        }
        self.garmin_gear_loading = true;
        self.worker.send(WorkerCommand::FetchGarminGear);
    }

    pub fn save_strava_config(&mut self) {
        let client_id = self.strava_client_id_input.trim().to_owned();
        let client_secret = self.strava_client_secret_input.trim().to_owned();
        if client_id.is_empty() {
            self.strava_error = Some("Enter your Strava Client ID first.".to_owned());
            return;
        }
        self.strava_error = None;
        self.strava_busy = true;
        self.worker.send(WorkerCommand::SaveStravaConfig {
            client_id,
            client_secret,
        });
    }

    pub fn connect_strava(&mut self) {
        if self.strava_busy {
            return;
        }
        self.strava_error = None;
        self.strava_busy = true;
        self.strava_state = StravaAuthState::Connecting { auth_url: None };
        self.worker.connect_strava_async();
    }

    pub fn refresh_strava_gear(&mut self) {
        if self.strava_busy || !matches!(self.strava_state, StravaAuthState::Connected { .. }) {
            return;
        }
        self.strava_error = None;
        self.strava_busy = true;
        self.worker.send(WorkerCommand::RefreshStravaGear);
    }

    pub fn disconnect_strava(&mut self) {
        if self.strava_busy {
            return;
        }
        self.strava_error = None;
        self.strava_busy = true;
        self.worker.send(WorkerCommand::DisconnectStrava);
    }

    pub fn open_ride_editor(&mut self, sha256: &str) {
        self.editing_metadata = self.effective_metadata(sha256);
        self.editing_ride_sha = Some(sha256.to_owned());
    }

    pub fn save_ride_editor(&mut self) {
        if let Some(sha) = self.editing_ride_sha.take() {
            let mut draft = self.editing_metadata.clone();
            draft.title = draft.title.trim().to_owned();
            draft.description = draft.description.trim().to_owned();
            self.ledger.set_draft(sha, draft);
            self.save_ledger();
        }
    }

    pub fn clear_ride_editor_draft(&mut self) {
        if let Some(sha) = self.editing_ride_sha.clone() {
            self.editing_metadata = RideMetadata::default();
            self.ledger.metadata_drafts.remove(&sha);
            self.save_ledger();
        }
    }

    pub fn clear_ride_draft(&mut self, sha256: &str) {
        if self.ledger.metadata_drafts.remove(sha256).is_some() {
            self.save_ledger();
            self.set_banner(
                BannerKind::Info,
                "Draft Cleared",
                "Removed saved pre-sync details for this activity.",
            );
        }
    }

    pub fn open_containing_folder(&mut self, path: &std::path::Path) {
        let dir = path.parent().unwrap_or(path);
        if let Err(err) = std::process::Command::new("xdg-open")
            .arg(dir)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
        {
            self.set_banner(
                BannerKind::Error,
                "Could Not Open Folder",
                format!("Failed to launch xdg-open: {err}"),
            );
        }
    }

    pub fn re_enable_garmin_sync(&mut self) {
        self.settings.sync_garmin_enabled = true;
        self.show_garmin_disabled_startup_alert = false;
        self.save_settings();
        self.set_banner(
            BannerKind::Success,
            "Garmin Sync Enabled",
            "Garmin Connect uploads are now enabled.",
        );
    }

    pub fn confirm_disable_garmin_sync(&mut self) {
        self.settings.sync_garmin_enabled = false;
        self.garmin_disable_confirm_step = 0;
        self.save_settings();
        self.set_banner(
            BannerKind::Warning,
            "Garmin Sync Disabled",
            "Garmin Connect uploads are turned off. You can re-enable them in Settings at any time.",
        );
    }

    fn ensure_sync_destination_ready(&mut self) -> bool {
        if !self.settings.sync_garmin_enabled && !self.settings.sync_strava_enabled {
            self.set_banner(
                BannerKind::Warning,
                "No Sync Destinations Enabled",
                "Enable Garmin Connect or Direct Strava Sync in Settings before uploading.",
            );
            self.active_tab = ActiveTab::Settings;
            return false;
        }
        if self.has_ready_sync_destination() {
            return true;
        }
        if self.settings.sync_garmin_enabled
            && !matches!(self.auth_state, AuthState::SignedIn { .. })
        {
            self.open_login_dialog();
            return false;
        }
        self.set_banner(
            BannerKind::Warning,
            "Strava Not Connected",
            "Connect your Strava API account in Settings before uploading.",
        );
        self.active_tab = ActiveTab::Settings;
        false
    }

    pub fn sync_unsynced_rides(&mut self) {
        if self.sync_progress.is_some() || !self.ensure_sync_destination_ready() {
            return;
        }
        let garmin_ready = self.is_garmin_ready();
        let strava_ready = self.is_strava_ready();
        let items: Vec<UploadItem> = self
            .activities
            .iter()
            .filter_map(|r| {
                let upload_garmin = garmin_ready && !self.ledger.is_synced(&r.sha256);
                let upload_strava = strava_ready && !self.ledger.is_strava_synced(&r.sha256);
                if !upload_garmin && !upload_strava {
                    return None;
                }
                Some(UploadItem {
                    sha256: r.sha256.clone(),
                    filename: r.filename.clone(),
                    path: r.path.clone(),
                    metadata: self.effective_metadata(&r.sha256),
                    upload_garmin,
                    upload_strava,
                })
            })
            .collect();
        self.start_upload_batch(items);
    }

    pub fn sync_selected_rides(&mut self) {
        if self.sync_progress.is_some() || !self.ensure_sync_destination_ready() {
            return;
        }
        let garmin_ready = self.is_garmin_ready();
        let strava_ready = self.is_strava_ready();
        let items: Vec<UploadItem> = self
            .activities
            .iter()
            .filter(|r| self.selected_rides.contains(&r.sha256))
            .map(|r| {
                let want_garmin = garmin_ready && !self.ledger.is_synced(&r.sha256);
                let want_strava = strava_ready && !self.ledger.is_strava_synced(&r.sha256);
                let (upload_garmin, upload_strava) = if want_garmin || want_strava {
                    (want_garmin, want_strava)
                } else {
                    (garmin_ready, strava_ready)
                };
                UploadItem {
                    sha256: r.sha256.clone(),
                    filename: r.filename.clone(),
                    path: r.path.clone(),
                    metadata: self.effective_metadata(&r.sha256),
                    upload_garmin,
                    upload_strava,
                }
            })
            .collect();
        self.start_upload_batch(items);
    }

    fn start_upload_batch(&mut self, items: Vec<UploadItem>) {
        if items.is_empty() {
            self.set_banner(
                BannerKind::Info,
                "Nothing to Upload",
                "All selected activities are already synced.",
            );
            return;
        }
        let total = items.len();
        let first = items[0].clone();
        self.sync_progress = Some(SyncProgress {
            current_sha256: first.sha256,
            current_filename: first.filename,
            current_index: 0,
            completed: 0,
            total,
        });
        self.worker.send(WorkerCommand::UploadBatch(items));
    }

    pub fn reconcile_with_garmin(&mut self) {
        if self.reconcile_in_progress || self.sync_progress.is_some() {
            return;
        }
        if !matches!(self.auth_state, AuthState::SignedIn { .. }) {
            self.open_login_dialog();
            return;
        }

        let dates: Vec<chrono::DateTime<chrono::Utc>> = self
            .activities
            .iter()
            .filter(|r| !self.ledger.is_synced(&r.sha256))
            .filter_map(|r| r.started_at)
            .collect();

        let (Some(min_dt), Some(max_dt)) = (dates.iter().min(), dates.iter().max()) else {
            self.set_banner(
                BannerKind::Info,
                "Nothing to Reconcile",
                "No unsynced activities with timestamps were found on the device.",
            );
            return;
        };

        // Pad by 1 day on each end to safely cover UTC/local timezone differences.
        let start_date = (*min_dt - chrono::Duration::days(1))
            .format("%Y-%m-%d")
            .to_string();
        let end_date = (*max_dt + chrono::Duration::days(1))
            .format("%Y-%m-%d")
            .to_string();

        self.reconcile_in_progress = true;
        self.worker.send(WorkerCommand::ReconcileActivities {
            start_date,
            end_date,
        });
    }

    pub fn mark_selected_as_synced(&mut self) {
        let mut count = 0usize;
        let mark_garmin = self.settings.sync_garmin_enabled;
        let mark_strava = self.settings.sync_strava_enabled;
        for ride in &self.activities {
            if self.selected_rides.contains(&ride.sha256) && self.is_ride_unsynced(&ride.sha256) {
                if mark_garmin && !self.ledger.is_synced(&ride.sha256) {
                    self.ledger.record_with_source(
                        ride.sha256.clone(),
                        ride.filename.clone(),
                        None,
                        SyncSource::Manual,
                    );
                }
                if mark_strava && !self.ledger.is_strava_synced(&ride.sha256) {
                    self.ledger.record_strava(
                        ride.sha256.clone(),
                        ride.filename.clone(),
                        None,
                        SyncSource::Manual,
                    );
                }
                self.failed_uploads.remove(&ride.sha256);
                count += 1;
            }
        }
        self.selected_rides.clear();
        if count > 0 {
            self.save_ledger();
            self.set_banner(
                BannerKind::Success,
                "Marked as Synced",
                format!("{count} selected activity/activities recorded as already synced locally."),
            );
        }
    }

    pub fn mark_all_unsynced_as_synced(&mut self) {
        let mut count = 0usize;
        let mark_garmin = self.settings.sync_garmin_enabled;
        let mark_strava = self.settings.sync_strava_enabled;
        for ride in &self.activities {
            if self.is_ride_unsynced(&ride.sha256) {
                if mark_garmin && !self.ledger.is_synced(&ride.sha256) {
                    self.ledger.record_with_source(
                        ride.sha256.clone(),
                        ride.filename.clone(),
                        None,
                        SyncSource::Manual,
                    );
                }
                if mark_strava && !self.ledger.is_strava_synced(&ride.sha256) {
                    self.ledger.record_strava(
                        ride.sha256.clone(),
                        ride.filename.clone(),
                        None,
                        SyncSource::Manual,
                    );
                }
                self.failed_uploads.remove(&ride.sha256);
                count += 1;
            }
        }
        self.selected_rides.clear();
        if count > 0 {
            self.save_ledger();
            self.set_banner(
                BannerKind::Success,
                "Baseline Saved",
                format!("All {count} activities on device marked as already synced."),
            );
        }
    }

    pub fn select_all_unsynced(&mut self) {
        self.selected_rides = self
            .activities
            .iter()
            .filter(|r| self.is_ride_unsynced(&r.sha256))
            .map(|r| r.sha256.clone())
            .collect();
    }

    pub fn forget_selected_from_ledger(&mut self) {
        let mut changed = false;
        for sha in &self.selected_rides {
            if self.ledger.forget(sha) {
                changed = true;
            }
            self.failed_uploads.remove(sha);
        }
        if changed {
            self.save_ledger();
            self.set_banner(
                BannerKind::Info,
                "Marked as Unsynced",
                "Selected activities removed from the local sync ledger.",
            );
        }
    }

    pub fn clear_ledger(&mut self) {
        self.ledger.entries.clear();
        self.ledger.strava_entries.clear();
        self.failed_uploads.clear();
        self.save_ledger();
        self.set_banner(
            BannerKind::Info,
            "Sync Ledger Cleared",
            "Local upload history has been reset.",
        );
    }

    pub fn mount_detected_device(&mut self, block_device: &str) {
        if self.mount_in_progress {
            return;
        }
        self.mount_in_progress = true;
        self.worker.mount_device_async(block_device.to_owned());
    }

    pub fn eject_current_device(&mut self) {
        if self.eject_in_progress || self.sync_progress.is_some() {
            return;
        }
        if let DeviceState::Connected(dev) = self.device_state.clone() {
            if dev.is_custom_dir {
                return;
            }
            self.eject_in_progress = true;
            self.worker.eject_device_async(dev);
        }
    }

    pub fn save_settings(&self) {
        self.settings
            .save_async(&self.writer, &self.dirs.config.join("settings.json"));
    }

    pub fn save_ledger(&self) {
        self.ledger
            .save_async(&self.writer, &self.dirs.state.join("ledger.json"));
    }

    fn set_banner(
        &mut self,
        kind: BannerKind,
        title: impl Into<String>,
        message: impl Into<String>,
    ) {
        self.banner = Some(Banner {
            kind,
            title: title.into(),
            message: message.into(),
        });
    }

    fn request_show_window(&mut self, ctx: &egui::Context) {
        if self.window_open {
            if !fastframe_shell::window::raise_on_compositor() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
        } else {
            self.wants_show = true;
        }
    }

    fn send_notification(&self, key: &str, title: &str, body: &str) {
        let Some(client) = &self.notifications else {
            return;
        };
        let tx = self.ext_tx.clone();
        let waker = self.waker.clone();
        let _ = client.show_with(
            Notification::new(title)
                .body(body)
                .key(key)
                .sound(Sound::Default),
            move |event| {
                if matches!(event, NotifyEvent::Activated { .. }) {
                    let _ = tx.send(ExternalCommand::Show);
                    waker.wake();
                }
            },
        );
    }

    fn refresh_tray(&mut self) {
        if self.tray.is_none() {
            return;
        }
        let unsynced = self.unsynced_count();
        let ready = self.has_ready_sync_destination();
        let syncing = self.sync_progress.is_some();

        let (status_label, can_sync, can_eject) = match &self.device_state {
            DeviceState::Connected(dev) => {
                let text = if syncing {
                    format!("{} — syncing…", dev.name)
                } else if unsynced > 0 {
                    format!("{} — {unsynced} new", dev.name)
                } else {
                    format!("{} — up to date", dev.name)
                };
                (
                    text,
                    ready && unsynced > 0 && !syncing,
                    !dev.is_custom_dir && !syncing,
                )
            }
            DeviceState::Unmounted { model, .. } => {
                (format!("{model} plugged in (unmounted)"), false, false)
            }
            DeviceState::Disconnected => ("No Garmin Edge connected".to_owned(), false, false),
        };

        let signature = format!("{status_label}|{can_sync}|{can_eject}");
        if signature == self.tray_status_signature {
            return;
        }
        self.tray_status_signature = signature;
        if let Some(tray) = &mut self.tray {
            tray.set_label("status", &status_label);
            tray.set_enabled("sync", can_sync);
            tray.set_enabled("eject", can_eject);
            tray.set_tooltip(format!("EdgeSync\n{status_label}"));
        }
    }
}

impl Resident for EdgeSyncApp {
    fn closed(&self) -> Closed {
        if !self.quit_requested && self.hide_intent {
            Closed::Hide
        } else {
            Closed::Quit
        }
    }

    fn window_gone(&mut self) {
        self.window_open = false;
        self.hide_intent = false;
        self.wants_show = false;
    }

    fn headless_frame(&mut self, ctx: &egui::Context) -> Headless {
        self.tick(ctx);
        if self.quit_requested {
            Headless::Quit
        } else if self.wants_show {
            Headless::Show
        } else {
            Headless::WaitFor(POLL_INTERVAL_HIDDEN)
        }
    }

    fn start_hidden(&mut self) -> bool {
        if !self.hides_to_tray() {
            return false;
        }
        self.hide_intent = true;
        true
    }

    fn shutdown(&mut self) {
        self.save_settings();
        self.save_ledger();
        self.writer.flush(fastframe_file::FLUSH_TIMEOUT);
        self.worker.send(WorkerCommand::Shutdown);
    }
}
