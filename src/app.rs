//! Core EdgeSync application state, background orchestration, system tray,
//! desktop notifications, and `fastframe-shell::Resident` lifecycle.

use std::collections::{BTreeSet, HashMap, HashSet};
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

use crate::activity_icons::ActivityIcon;
use crate::archive;
use crate::device::{self, CourseFile, CourseLocation, DeviceState, MountTarget};
use crate::fit::{ActivityFile, ActivityTelemetry};
use crate::icon;
use crate::ledger::{AppSettings, GarminProfile, GearItem, RideMetadata, SyncLedger, SyncSource};
use crate::map_tiles::{DecodedTile, MapTileStyle, TileKey};
use crate::onepassword::{self, OpCandidate, OpCredentials, OpLookupResult};
use crate::theme::{APP_SLUG, ThemeManager};
use crate::ui;
use crate::uploader::{
    self, GarminGearPayload, UploadItem, WorkerCommand, WorkerEvent, WorkerHandle,
};
use crate::workflows::{self, ActivityStatusFilter, BatchEditState};

/// How often to scan for USB device changes while the window is open.
const POLL_INTERVAL_VISIBLE: Duration = Duration::from_secs(2);
/// How often to scan for USB device changes while hidden in the tray.
const POLL_INTERVAL_HIDDEN: Duration = Duration::from_secs(4);

/// Active tab inside the Edit Activity Details right-hand `Sheet`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EditSheetTab {
    #[default]
    Details,
    Analysis,
}

/// Coloring strategy for the GPS route polyline on the Analysis tab.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RouteColorMode {
    Solid,
    #[default]
    Elevation,
    Speed,
    HeartRate,
}

impl RouteColorMode {
    pub const ALL: &'static [RouteColorMode] =
        &[Self::Solid, Self::Elevation, Self::Speed, Self::HeartRate];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Solid => "Solid",
            Self::Elevation => "Elev",
            Self::Speed => "Speed",
            Self::HeartRate => "HR",
        }
    }
}

/// Selectable time-series stream plotted in the Analysis telemetry chart.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TelemetryStream {
    #[default]
    Speed,
    Elevation,
    HeartRate,
    Cadence,
    Power,
}

impl TelemetryStream {
    pub const ALL: &'static [TelemetryStream] = &[
        Self::Speed,
        Self::Elevation,
        Self::HeartRate,
        Self::Cadence,
        Self::Power,
    ];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Speed => "Speed",
            Self::Elevation => "Elev",
            Self::HeartRate => "HR",
            Self::Cadence => "Cadence",
            Self::Power => "Power",
        }
    }
}

pub(crate) fn telemetry_has_stream(t: &ActivityTelemetry, stream: TelemetryStream) -> bool {
    match stream {
        TelemetryStream::Speed => t.has_speed,
        TelemetryStream::Elevation => t.has_elevation,
        TelemetryStream::HeartRate => t.has_hr,
        TelemetryStream::Cadence => t.has_cadence,
        TelemetryStream::Power => t.has_power,
    }
}

pub(crate) fn first_available_stream(t: &ActivityTelemetry) -> TelemetryStream {
    for &stream in TelemetryStream::ALL {
        if telemetry_has_stream(t, stream) {
            return stream;
        }
    }
    TelemetryStream::Speed
}

/// Top-level navigation tab.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ActiveTab {
    #[default]
    Rides,
    Courses,
    Gear,
    Settings,
}

impl ActiveTab {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Rides => "Activities",
            Self::Courses => "Courses",
            Self::Gear => "Gear",
            Self::Settings => "Settings",
        }
    }
}

/// Active platform sub-view inside the Gear tab.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GearPlatform {
    #[default]
    Garmin,
    Strava,
}

/// Which activity source is displayed on the Activities tab.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ActivityViewSource {
    #[default]
    Device,
    Archive,
}

/// Editable form state for adding or editing a Garmin Connect gear item.
#[derive(Clone, Debug)]
pub struct GarminGearForm {
    pub editing_uuid: Option<String>,
    pub gear_type: String,
    pub name: String,
    pub brand: String,
    pub model: String,
    pub first_use_date: String,
    pub max_distance_input: String,
    pub notes: String,
}

impl GarminGearForm {
    #[must_use]
    pub fn new_default() -> Self {
        Self {
            editing_uuid: None,
            gear_type: "BIKE".to_owned(),
            name: String::new(),
            brand: "Other".to_owned(),
            model: String::new(),
            first_use_date: chrono::Local::now().format("%Y-%m-%d").to_string(),
            max_distance_input: String::new(),
            notes: String::new(),
        }
    }

    #[must_use]
    pub fn from_item(item: &GearItem, imperial: bool) -> Self {
        let max_distance_input = item
            .max_distance_m
            .filter(|&m| m > 0.0)
            .map(|m| {
                let val = if imperial { m / 1609.344 } else { m / 1000.0 };
                format!("{val:.0}")
            })
            .unwrap_or_default();
        let gear_type = if item.gear_type.trim().is_empty() {
            "BIKE".to_owned()
        } else {
            item.gear_type.trim().to_ascii_uppercase()
        };
        Self {
            editing_uuid: Some(item.id.clone()),
            gear_type,
            name: item.name.clone(),
            brand: item.brand.clone(),
            model: item.model.clone(),
            first_use_date: if item.first_use_date.is_empty() {
                chrono::Local::now().format("%Y-%m-%d").to_string()
            } else {
                item.first_use_date.clone()
            },
            max_distance_input,
            notes: item.notes.clone(),
        }
    }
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
    pub archive_activities: Vec<ActivityFile>,
    pub archive_loading: bool,
    pub archive_loaded_dir: Option<PathBuf>,
    pub activity_source: ActivityViewSource,
    pub courses: Vec<CourseFile>,
    last_poll: Instant,
    auto_synced_for_device: Option<PathBuf>,
    auto_reconciled_on_launch: bool,
    auto_backed_up_shas: BTreeSet<String>,

    // Auth & dialogs
    pub auth_state: AuthState,
    pub garmin_profile: Option<GarminProfile>,
    garmin_avatar_texture: Option<egui::TextureHandle>,
    garmin_avatar_loaded_path: Option<String>,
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
    pub garmin_gear_mutating: bool,
    pub gear_platform: GearPlatform,
    pub gear_search: String,
    pub gear_show_retired: bool,
    pub gear_table_state: TableState,
    pub gear_context_id: Option<String>,
    pub gear_editor: Option<GarminGearForm>,
    pub gear_editor_error: Option<String>,
    pub pending_delete_gear: Option<GearItem>,

    // Garmin sync safeguards
    pub show_garmin_disabled_startup_alert: bool,
    pub garmin_disable_confirm_step: u8,

    // Pre-sync ride metadata editor (single + batch) & lazy activity inspection
    pub editing_ride_sha: Option<String>,
    pub editing_metadata: RideMetadata,
    pub edit_sheet_tab: EditSheetTab,
    pub route_color_mode: RouteColorMode,
    pub map_tile_style: MapTileStyle,
    pub telemetry_stream: TelemetryStream,
    pub inspected_telemetry_sha: Option<String>,
    pub inspected_telemetry: Option<ActivityTelemetry>,
    pub inspected_telemetry_loading: bool,
    pub inspected_telemetry_error: Option<String>,
    pub gpx_export_in_progress: bool,
    pending_map_tiles: HashMap<TileKey, DecodedTile>,
    map_tile_textures: HashMap<TileKey, egui::TextureHandle>,
    map_tile_requested: HashSet<TileKey>,
    pub show_batch_edit: bool,
    pub batch_edit: BatchEditState,
    pub settings_sport_rule: ActivityIcon,
    pub tray_autostart_enabled: bool,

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
    pub backup_in_progress: bool,
    pub delete_in_progress: bool,
    pub course_transfer_in_progress: bool,
    pub course_picker_open: bool,
    pub show_delete_activities_confirm: bool,
    pub show_prune_dialog: bool,
    pub prune_mode_all_synced: bool,
    pub pending_delete_course: Option<CourseFile>,
    pub failed_uploads: HashMap<String, String>,
    pub mount_in_progress: bool,
    pub eject_in_progress: bool,
    /// Targets we already tried to auto-mount while connected, preventing retry loops on error.
    attempted_automount_targets: HashSet<String>,
    /// Set after a user-initiated Eject so we never immediately auto-remount until unplugged.
    suppress_automount_until_disconnect: bool,

    // UI view state
    pub active_tab: ActiveTab,
    pub last_non_settings_tab: ActiveTab,
    pub search_query: String,
    pub status_filter: ActivityStatusFilter,
    pub focus_search_requested: bool,
    pub show_shortcuts_dialog: bool,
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
            archive_activities: Vec::new(),
            archive_loading: false,
            archive_loaded_dir: None,
            activity_source: ActivityViewSource::Device,
            courses: Vec::new(),
            last_poll: Instant::now() - POLL_INTERVAL_VISIBLE,
            auto_synced_for_device: None,
            auto_reconciled_on_launch: false,
            auto_backed_up_shas: BTreeSet::new(),
            auth_state: AuthState::Checking,
            garmin_profile: None,
            garmin_avatar_texture: None,
            garmin_avatar_loaded_path: None,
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
            garmin_gear_mutating: false,
            gear_platform: GearPlatform::Garmin,
            gear_search: String::new(),
            gear_show_retired: false,
            gear_table_state: TableState::default(),
            gear_context_id: None,
            gear_editor: None,
            gear_editor_error: None,
            pending_delete_gear: None,
            show_garmin_disabled_startup_alert,
            garmin_disable_confirm_step: 0,
            editing_ride_sha: None,
            editing_metadata: RideMetadata::default(),
            edit_sheet_tab: EditSheetTab::Details,
            route_color_mode: RouteColorMode::Elevation,
            map_tile_style: MapTileStyle::Auto,
            telemetry_stream: TelemetryStream::Speed,
            inspected_telemetry_sha: None,
            inspected_telemetry: None,
            inspected_telemetry_loading: false,
            inspected_telemetry_error: None,
            gpx_export_in_progress: false,
            pending_map_tiles: HashMap::new(),
            map_tile_textures: HashMap::new(),
            map_tile_requested: HashSet::new(),
            show_batch_edit: false,
            batch_edit: BatchEditState::default(),
            settings_sport_rule: ActivityIcon::RoadCycling,
            tray_autostart_enabled: workflows::is_tray_autostart_enabled(),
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
            backup_in_progress: false,
            delete_in_progress: false,
            course_transfer_in_progress: false,
            course_picker_open: false,
            show_delete_activities_confirm: false,
            show_prune_dialog: false,
            prune_mode_all_synced: false,
            pending_delete_course: None,
            failed_uploads: HashMap::new(),
            mount_in_progress: false,
            eject_in_progress: false,
            attempted_automount_targets: HashSet::new(),
            suppress_automount_until_disconnect: false,
            active_tab: ActiveTab::Rides,
            last_non_settings_tab: ActiveTab::Rides,
            search_query: String::new(),
            status_filter: ActivityStatusFilter::All,
            focus_search_requested: false,
            show_shortcuts_dialog: false,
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
        self.garmin_avatar_texture = None;
        self.garmin_avatar_loaded_path = None;
        self.map_tile_textures.clear();
        self.pending_map_tiles.clear();
        self.map_tile_requested.clear();
        if let Some(tray) = &mut self.tray {
            tray.attach();
        }
        self.themes.sync_to_ctx(
            ctx,
            self.settings.follow_system_theme,
            self.settings.dark_mode,
            self.settings.custom_theme.as_deref(),
        );
    }

    /// Lazily decodes the cached Garmin Connect profile avatar into an `egui::Image`,
    /// enforcing decode limits and capping texture resolution to 256×256.
    pub fn garmin_avatar_image(&mut self, ctx: &egui::Context) -> Option<egui::Image<'static>> {
        let path = self
            .garmin_profile
            .as_ref()
            .and_then(|p| p.avatar_path.as_deref())?;
        if self.garmin_avatar_loaded_path.as_deref() != Some(path) {
            self.garmin_avatar_loaded_path = Some(path.to_owned());
            self.garmin_avatar_texture = std::fs::read(path)
                .ok()
                .and_then(|bytes| {
                    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
                        .with_guessed_format()
                        .ok()?;
                    let mut limits = image::Limits::default();
                    limits.max_image_width = Some(4096);
                    limits.max_image_height = Some(4096);
                    limits.max_alloc = Some(64 * 1024 * 1024);
                    reader.limits(limits);
                    reader.decode().ok()
                })
                .map(|img| {
                    let img = if img.width() > 256 || img.height() > 256 {
                        img.thumbnail(256, 256)
                    } else {
                        img
                    };
                    let rgba = img.to_rgba8();
                    let size = [rgba.width() as usize, rgba.height() as usize];
                    let color_img = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
                    ctx.load_texture(
                        "edgesync-garmin-avatar",
                        color_img,
                        egui::TextureOptions::LINEAR,
                    )
                });
        }
        self.garmin_avatar_texture
            .as_ref()
            .map(|tex| egui::Image::from_texture((tex.id(), tex.resolution_vec2())))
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

    /// Default local `.fit` backup archive path.
    #[must_use]
    pub fn default_backup_dir(&self) -> PathBuf {
        archive::default_archive_dir(&self.dirs)
    }

    /// Active local `.fit` backup archive path (user override or default).
    #[must_use]
    pub fn effective_backup_dir(&self) -> PathBuf {
        self.settings
            .effective_backup_dir(&self.default_backup_dir())
    }

    /// Number of route/course files queued in `Garmin/NewFiles/` awaiting import on next boot.
    #[must_use]
    pub fn queued_courses_count(&self) -> usize {
        self.courses
            .iter()
            .filter(|c| c.location == CourseLocation::QueuedNewFiles)
            .count()
    }

    /// Number of activities currently on the connected device that have a local backup on disk.
    #[must_use]
    pub fn backed_up_on_device_count(&self) -> usize {
        self.activities
            .iter()
            .filter(|r| self.ledger.is_backed_up(&r.sha256))
            .count()
    }

    /// Returns whether an activity is considered safely synced (to all enabled destinations, or
    /// to at least one destination if both toggles are currently off).
    #[must_use]
    pub fn is_activity_synced(&self, sha256: &str) -> bool {
        if self.settings.sync_garmin_enabled || self.settings.sync_strava_enabled {
            self.ledger.is_synced_for(
                sha256,
                self.settings.sync_garmin_enabled,
                self.settings.sync_strava_enabled,
            )
        } else {
            self.ledger.is_synced(sha256) || self.ledger.is_strava_synced(sha256)
        }
    }

    /// Returns synced activities on the connected device matching the current Prune dialog criteria.
    #[must_use]
    pub fn prune_candidates(&self) -> Vec<&ActivityFile> {
        let cutoff = chrono::Utc::now()
            - chrono::Duration::days(i64::from(self.settings.prune_older_than_days));
        self.activities
            .iter()
            .filter(|r| {
                if !self.is_activity_synced(&r.sha256) {
                    return false;
                }
                if self.prune_mode_all_synced {
                    true
                } else {
                    r.started_at.is_some_and(|dt| dt <= cutoff)
                }
            })
            .collect()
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

    /// Returns the list of activities currently shown on the Activities tab
    /// (connected Garmin Edge or offline local backup archive).
    #[must_use]
    pub fn active_activities(&self) -> &[ActivityFile] {
        match self.activity_source {
            ActivityViewSource::Device => &self.activities,
            ActivityViewSource::Archive => &self.archive_activities,
        }
    }

    /// Looks up an activity by SHA-256 across the active view first, then the secondary list.
    #[must_use]
    pub fn find_activity(&self, sha256: &str) -> Option<&ActivityFile> {
        self.active_activities()
            .iter()
            .find(|a| a.sha256 == sha256)
            .or_else(|| self.activities.iter().find(|a| a.sha256 == sha256))
            .or_else(|| self.archive_activities.iter().find(|a| a.sha256 == sha256))
    }

    /// Switches the Activities tab to Device or Local Archive, scanning the archive
    /// on a background thread if needed.
    pub fn set_activity_source(&mut self, source: ActivityViewSource) {
        if self.activity_source != source {
            self.activity_source = source;
            self.selected_rides.clear();
        }
        if source == ActivityViewSource::Archive {
            let dir = self.effective_backup_dir();
            if self.archive_loaded_dir.as_deref() != Some(dir.as_path()) && !self.archive_loading {
                self.refresh_archive_now();
            }
        }
    }

    /// Triggers a non-blocking background scan of the local `.fit` backup archive.
    pub fn refresh_archive_now(&mut self) {
        let dir = self.effective_backup_dir();
        let cache_file = self.dirs.cache.join("archive_index.json");
        self.archive_loading = true;
        self.worker.scan_archive_async(dir, cache_file);
    }

    /// Returns whether any modal dialog or right-hand sheet is currently open.
    #[must_use]
    pub fn has_open_modal(&self) -> bool {
        self.show_login_dialog
            || self.show_mfa_dialog
            || self.show_garmin_disabled_startup_alert
            || self.garmin_disable_confirm_step > 0
            || self.editing_ride_sha.is_some()
            || self.show_batch_edit
            || self.show_mark_all_confirm
            || self.show_delete_activities_confirm
            || self.show_prune_dialog
            || self.pending_delete_course.is_some()
            || self.gear_editor.is_some()
            || self.pending_delete_gear.is_some()
            || self.show_shortcuts_dialog
    }

    /// Returns the effective pre-sync metadata for a ride (draft merged with default gear IDs).
    #[must_use]
    pub fn effective_metadata(&self, sha256: &str) -> RideMetadata {
        if let Some(draft) = self.ledger.get_draft(sha256) {
            return draft.clone();
        }
        let activity = self.find_activity(sha256);
        let fit_sport = activity.map(|a| a.sport.as_str()).unwrap_or("Cycling");
        let kind = ActivityIcon::for_activity(None, fit_sport, false, false);
        workflows::resolve_defaults_for_sport(
            &self.settings,
            kind,
            activity.and_then(|a| a.started_at),
            activity.and_then(|a| a.distance_m),
        )
    }

    /// Toggles Linux `systemd --user` tray autostart (`edgesync --tray`).
    pub fn set_tray_autostart(&mut self, enabled: bool) {
        match workflows::set_tray_autostart(enabled) {
            Ok(msg) => {
                self.tray_autostart_enabled = enabled;
                self.set_banner(BannerKind::Success, "Tray Autostart Updated", msg);
            }
            Err(err) => {
                self.tray_autostart_enabled = workflows::is_tray_autostart_enabled();
                self.set_banner(BannerKind::Error, "Tray Autostart Failed", err);
            }
        }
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
            self.themes.sync_to_ctx(
                ctx,
                self.settings.follow_system_theme,
                self.settings.dark_mode,
                self.settings.custom_theme.as_deref(),
            );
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

    fn apply_device_scan(
        &mut self,
        next: DeviceState,
        activities: Vec<ActivityFile>,
        courses: Vec<CourseFile>,
    ) {
        let prev = self.device_state.clone();

        match &next {
            DeviceState::Connected(dev) => {
                self.activities = activities;
                self.courses = courses;
                // Backfill cached metrics on archived entries so Monthly/YTD summaries
                // remain accurate even after activities are pruned from the Edge.
                let mut metrics_updated = false;
                for act in &self.activities {
                    if self.ledger.update_backup_metrics(act) {
                        metrics_updated = true;
                    }
                }
                if metrics_updated {
                    self.save_ledger();
                }
                // Keep selection & failure map clean if files disappeared
                let valid: BTreeSet<&str> =
                    self.activities.iter().map(|r| r.sha256.as_str()).collect();
                if self.activity_source == ActivityViewSource::Device {
                    self.selected_rides
                        .retain(|sha| valid.contains(sha.as_str()));
                }
                self.failed_uploads
                    .retain(|sha, _| valid.contains(sha.as_str()));

                self.attempted_automount_targets.clear();
                let newly_connected = !matches!(&prev, DeviceState::Connected(old) if old.mount_point == dev.mount_point);
                if newly_connected {
                    self.activity_source = ActivityViewSource::Device;
                    self.selected_rides.clear();
                    self.auto_backed_up_shas.clear();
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
            DeviceState::Unmounted {
                target,
                model,
                label,
            } => {
                self.activities.clear();
                self.activities.shrink_to_fit();
                self.courses.clear();
                self.courses.shrink_to_fit();
                if self.activity_source == ActivityViewSource::Device {
                    self.selected_rides.clear();
                }
                self.failed_uploads.clear();
                self.failed_uploads.shrink_to_fit();
                self.auto_synced_for_device = None;
                self.auto_backed_up_shas.clear();

                let should_automount = self.settings.auto_mount_device
                    && !self.mount_in_progress
                    && !self.eject_in_progress
                    && !self.suppress_automount_until_disconnect
                    && !self.attempted_automount_targets.contains(target.as_str());

                if should_automount {
                    self.attempted_automount_targets
                        .insert(target.as_str().to_owned());
                    self.mount_in_progress = true;
                    self.worker.mount_device_async(target.clone());
                } else {
                    let newly_unmounted = !matches!(prev, DeviceState::Unmounted { .. });
                    if newly_unmounted
                        && !self.mount_in_progress
                        && !self.suppress_automount_until_disconnect
                        && self.settings.notify_on_connect
                    {
                        self.send_notification(
                            "device-unmounted",
                            &format!("{model} plugged in"),
                            &format!("{label} detected — open EdgeSync to mount and sync."),
                        );
                    }
                }
            }
            DeviceState::Disconnected => {
                self.activities.clear();
                self.activities.shrink_to_fit();
                self.courses.clear();
                self.courses.shrink_to_fit();
                if self.activity_source == ActivityViewSource::Device {
                    self.selected_rides.clear();
                }
                self.failed_uploads.clear();
                self.failed_uploads.shrink_to_fit();
                self.auto_synced_for_device = None;
                self.auto_backed_up_shas.clear();
                self.attempted_automount_targets.clear();
                self.suppress_automount_until_disconnect = false;
            }
        }

        self.device_state = next;
        self.maybe_auto_backup_activities();
        self.maybe_auto_reconcile_on_launch();
    }

    fn maybe_auto_backup_activities(&mut self) {
        if !self.settings.auto_backup_enabled
            || self.backup_in_progress
            || self.delete_in_progress
            || !matches!(self.device_state, DeviceState::Connected(_))
        {
            return;
        }
        let pending: Vec<ActivityFile> = self
            .activities
            .iter()
            .filter(|r| {
                !self.ledger.is_backed_up(&r.sha256)
                    && !self.auto_backed_up_shas.contains(&r.sha256)
            })
            .cloned()
            .collect();
        if pending.is_empty() {
            return;
        }
        for act in &pending {
            self.auto_backed_up_shas.insert(act.sha256.clone());
        }
        self.backup_in_progress = true;
        let archive_root = self.effective_backup_dir();
        self.worker
            .backup_activities_async(pending, archive_root, true);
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
                profile,
                error,
            } => {
                if authenticated {
                    let name = profile
                        .as_ref()
                        .map(|p| p.display_name.clone())
                        .or(display_name)
                        .unwrap_or_else(|| "Garmin Connect".to_owned());
                    self.garmin_profile = profile.or_else(|| {
                        Some(GarminProfile {
                            display_name: name.clone(),
                            ..Default::default()
                        })
                    });
                    self.garmin_avatar_texture = None;
                    self.garmin_avatar_loaded_path = None;
                    self.auth_state = AuthState::SignedIn { display_name: name };
                    self.refresh_garmin_gear();
                    self.maybe_auto_reconcile_on_launch();
                } else {
                    self.auth_state = AuthState::SignedOut;
                    self.garmin_profile = None;
                    self.garmin_avatar_texture = None;
                    self.garmin_avatar_loaded_path = None;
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
                profile,
                error,
            } => {
                self.show_mfa_dialog = false;
                self.mfa_code.clear();
                self.mfa_error = None;
                self.op_otp_busy = false;
                self.login_password.clear();
                if ok {
                    let name = profile
                        .as_ref()
                        .map(|p| p.display_name.clone())
                        .or(display_name)
                        .unwrap_or_else(|| "Garmin Connect".to_owned());
                    self.garmin_profile = profile.or_else(|| {
                        Some(GarminProfile {
                            display_name: name.clone(),
                            ..Default::default()
                        })
                    });
                    self.garmin_avatar_texture = None;
                    self.garmin_avatar_loaded_path = None;
                    self.auth_state = AuthState::SignedIn {
                        display_name: name.clone(),
                    };
                    self.show_login_dialog = false;
                    self.login_error = None;
                    self.op_status = None;
                    self.op_candidates.clear();
                    self.op_candidates.shrink_to_fit();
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
                    self.garmin_profile = None;
                    self.garmin_avatar_texture = None;
                    self.garmin_avatar_loaded_path = None;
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
                    self.garmin_profile = None;
                    self.garmin_avatar_texture = None;
                    self.garmin_avatar_loaded_path = None;
                    self.garmin_gear.clear();
                    self.garmin_gear.shrink_to_fit();
                    self.garmin_gear_loading = false;
                    self.op_candidates.clear();
                    self.op_candidates.shrink_to_fit();
                    self.op_active_item = None;
                    self.failed_uploads.clear();
                    self.failed_uploads.shrink_to_fit();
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
                match result {
                    Ok(items) => {
                        self.garmin_gear = items;
                    }
                    Err(err) if self.active_tab == ActiveTab::Gear => {
                        self.set_banner(BannerKind::Error, "Could Not Load Garmin Gear", err);
                    }
                    Err(_) => {}
                }
            }
            WorkerEvent::GarminGearMutated {
                action,
                deleted_uuid,
                result,
            } => {
                self.garmin_gear_mutating = false;
                match result {
                    Ok(()) => {
                        self.gear_editor = None;
                        self.gear_editor_error = None;
                        if let Some(del_id) = deleted_uuid
                            && self.settings.default_garmin_gear_id.as_deref()
                                == Some(del_id.as_str())
                        {
                            self.settings.default_garmin_gear_id = None;
                            self.save_settings();
                        }
                        self.set_banner(BannerKind::Success, "Garmin Gear Updated", action);
                        self.refresh_garmin_gear();
                    }
                    Err(err) => {
                        if self.gear_editor.is_some() {
                            self.gear_editor_error = Some(err);
                        } else {
                            self.set_banner(BannerKind::Error, "Garmin Gear Error", err);
                        }
                    }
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
            WorkerEvent::DeviceScanned {
                state,
                activities,
                courses,
            } => {
                self.apply_device_scan(state, activities, courses);
            }
            WorkerEvent::ArchiveScanned { dir, activities } => {
                self.archive_loading = false;
                self.archive_loaded_dir = Some(dir);
                let mut metrics_updated = false;
                for act in &activities {
                    if self.ledger.get_backup(&act.sha256).is_none() {
                        self.ledger.record_backup(
                            act.sha256.clone(),
                            act.filename.clone(),
                            &act.path,
                        );
                        metrics_updated = true;
                    }
                    if self.ledger.update_backup_metrics(act) {
                        metrics_updated = true;
                    }
                }
                if metrics_updated {
                    self.save_ledger();
                }
                self.archive_activities = activities;
                if self.activity_source == ActivityViewSource::Archive {
                    let valid: BTreeSet<&str> = self
                        .archive_activities
                        .iter()
                        .map(|r| r.sha256.as_str())
                        .collect();
                    self.selected_rides
                        .retain(|sha| valid.contains(sha.as_str()));
                }
            }
            WorkerEvent::BackupFinished { report, automatic } => {
                self.backup_in_progress = false;
                if !report.archived.is_empty() {
                    for (sha, filename, path) in &report.archived {
                        self.ledger
                            .record_backup(sha.clone(), filename.clone(), path);
                        if let Some(act) = self.activities.iter().find(|a| a.sha256 == *sha) {
                            self.ledger.update_backup_metrics(act);
                        }
                    }
                    self.save_ledger();
                }

                if !report.failures.is_empty() {
                    let first = &report.failures[0];
                    self.set_banner(
                        BannerKind::Warning,
                        "Local Backup Incomplete",
                        format!(
                            "Backed up {} file(s); {} failed (e.g. {}: {}).",
                            report.newly_copied,
                            report.failures.len(),
                            first.0,
                            first.1
                        ),
                    );
                } else if !automatic {
                    let dest = self.effective_backup_dir();
                    let msg = if report.newly_copied > 0 {
                        format!(
                            "Archived {} new .fit file(s) ({} already backed up) in {}.",
                            report.newly_copied,
                            report.already_present,
                            dest.display()
                        )
                    } else {
                        format!(
                            "All {} activity file(s) are already backed up in {}.",
                            report.already_present,
                            dest.display()
                        )
                    };
                    self.set_banner(BannerKind::Success, "Local Backup Complete", msg);
                } else if report.newly_copied > 0 && self.banner.is_none() {
                    self.set_banner(
                        BannerKind::Info,
                        "Activities Backed Up Locally",
                        format!(
                            "Mirrored {} new .fit file(s) to {}.",
                            report.newly_copied,
                            self.effective_backup_dir().display()
                        ),
                    );
                }
            }
            WorkerEvent::ActivitiesDeleted(report) => {
                self.delete_in_progress = false;
                if !report.verified_backups.is_empty() {
                    for (sha, filename, path) in &report.verified_backups {
                        self.ledger
                            .record_backup(sha.clone(), filename.clone(), path);
                        if let Some(act) = self.activities.iter().find(|a| a.sha256 == *sha) {
                            self.ledger.update_backup_metrics(act);
                        }
                    }
                    self.save_ledger();
                }
                for sha in &report.deleted_shas {
                    self.selected_rides.remove(sha);
                }
                let deleted = report.deleted_shas.len();
                let freed = device::format_bytes(report.freed_bytes);
                if !report.failures.is_empty() {
                    let first = &report.failures[0];
                    self.set_banner(
                        BannerKind::Warning,
                        "Device Cleanup Finished with Warnings",
                        format!(
                            "Removed {deleted} file(s) ({freed} freed); {} kept on device ({}: {}).",
                            report.failures.len(),
                            first.0,
                            first.1
                        ),
                    );
                } else if deleted > 0 {
                    self.set_banner(
                        BannerKind::Success,
                        "Device Storage Freed",
                        format!(
                            "Removed {deleted} verified & backed-up activity file(s) from device ({freed} freed)."
                        ),
                    );
                }
                self.poll_device_now();
            }
            WorkerEvent::CoursesSent(result) => {
                self.course_transfer_in_progress = false;
                match result {
                    Ok(report) => {
                        let copied = report.copied.len();
                        let skipped = report.skipped.len();
                        if copied > 0 && skipped == 0 {
                            self.set_banner(
                                BannerKind::Success,
                                "Courses Queued on Device",
                                format!(
                                    "Copied {copied} file(s) to Garmin/NewFiles/. Eject and power-cycle your Garmin Edge to import."
                                ),
                            );
                        } else if copied > 0 {
                            self.set_banner(
                                BannerKind::Warning,
                                "Courses Partially Queued",
                                format!(
                                    "Copied {copied} file(s) to Garmin/NewFiles/; skipped {skipped} ({}: {}).",
                                    report.skipped[0].0, report.skipped[0].1
                                ),
                            );
                        } else if skipped > 0 {
                            self.set_banner(
                                BannerKind::Warning,
                                "No Courses Copied",
                                format!(
                                    "Skipped {skipped} file(s) — e.g. {}: {}.",
                                    report.skipped[0].0, report.skipped[0].1
                                ),
                            );
                        }
                        self.poll_device_now();
                    }
                    Err(err) => {
                        self.set_banner(BannerKind::Error, "Course Transfer Failed", err);
                    }
                }
            }
            WorkerEvent::CourseDeleted(result) => {
                self.course_transfer_in_progress = false;
                match result {
                    Ok(name) => {
                        self.set_banner(
                            BannerKind::Info,
                            "Course Removed",
                            format!("Removed {name} from device."),
                        );
                        self.poll_device_now();
                    }
                    Err(err) => {
                        self.set_banner(BannerKind::Error, "Could Not Remove Course", err);
                    }
                }
            }
            WorkerEvent::CourseFilesPicked(result) => {
                self.course_picker_open = false;
                match result {
                    Ok(paths) if !paths.is_empty() => {
                        self.send_course_paths(paths);
                    }
                    Ok(_) => {}
                    Err(err) => {
                        self.set_banner(BannerKind::Warning, "File Picker Unavailable", err);
                    }
                }
            }
            WorkerEvent::TelemetryLoaded { sha256, result } => {
                if self.inspected_telemetry_sha.as_deref() == Some(sha256.as_str()) {
                    self.inspected_telemetry_loading = false;
                    match result {
                        Ok(telemetry) => {
                            self.inspected_telemetry_error = None;
                            // Default chart stream to first available metric if current isn't present.
                            if !telemetry_has_stream(&telemetry, self.telemetry_stream) {
                                self.telemetry_stream = first_available_stream(&telemetry);
                            }
                            self.inspected_telemetry = Some(telemetry);
                        }
                        Err(err) => {
                            self.inspected_telemetry = None;
                            self.inspected_telemetry_error = Some(err);
                        }
                    }
                }
            }
            WorkerEvent::MapTileLoaded { key, result } => {
                if self.editing_ride_sha.is_some()
                    && let Ok(tile) = result
                {
                    if self.pending_map_tiles.len() >= 32 {
                        self.pending_map_tiles.clear();
                    }
                    self.pending_map_tiles.insert(key, tile);
                }
            }
            WorkerEvent::GpxExported(result) => {
                self.gpx_export_in_progress = false;
                match result {
                    Ok(Some(dest)) => {
                        self.set_banner(
                            BannerKind::Success,
                            "GPX Exported",
                            format!("Saved GPX track to {}", dest.display()),
                        );
                    }
                    Ok(None) => {}
                    Err(err) => {
                        self.set_banner(BannerKind::Error, "GPX Export Failed", err);
                    }
                }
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
                        self.suppress_automount_until_disconnect = true;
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

    pub fn open_add_gear_dialog(&mut self) {
        self.gear_editor_error = None;
        self.gear_editor = Some(GarminGearForm::new_default());
    }

    pub fn open_edit_gear_dialog(&mut self, item: &GearItem) {
        self.gear_editor_error = None;
        self.gear_editor = Some(GarminGearForm::from_item(
            item,
            self.settings.imperial_units,
        ));
    }

    pub fn submit_gear_editor(&mut self) {
        if self.garmin_gear_mutating {
            return;
        }
        let Some(form) = self.gear_editor.clone() else {
            return;
        };
        let name = form.name.trim().to_owned();
        if name.is_empty() {
            self.gear_editor_error = Some("Nickname is required.".to_owned());
            return;
        }
        let brand = form.brand.trim().to_owned();
        let brand = if brand.is_empty() {
            "Other".to_owned()
        } else {
            brand
        };
        let model = form.model.trim().to_owned();
        let model = if model.is_empty() {
            name.clone()
        } else {
            model
        };
        let first_use_date = form.first_use_date.trim().to_owned();
        if !first_use_date.is_empty()
            && chrono::NaiveDate::parse_from_str(&first_use_date, "%Y-%m-%d").is_err()
        {
            self.gear_editor_error =
                Some("First use date must be formatted as YYYY-MM-DD.".to_owned());
            return;
        }

        let max_distance_km = if form.max_distance_input.trim().is_empty() {
            None
        } else {
            match form.max_distance_input.trim().parse::<f64>() {
                Ok(v) if v > 0.0 => Some(if self.settings.imperial_units {
                    v * 1.609_344
                } else {
                    v
                }),
                _ => {
                    self.gear_editor_error =
                        Some("Max distance must be a positive number (or leave blank).".to_owned());
                    return;
                }
            }
        };

        let payload = GarminGearPayload {
            gear_type: if form.gear_type.trim().is_empty() {
                "BIKE".to_owned()
            } else {
                form.gear_type.trim().to_ascii_uppercase()
            },
            name,
            brand,
            model,
            first_use_date,
            max_distance_km,
            notes: form.notes.trim().to_owned(),
        };

        self.gear_editor_error = None;
        self.garmin_gear_mutating = true;
        if let Some(uuid) = form.editing_uuid {
            self.worker
                .send(WorkerCommand::UpdateGarminGear { uuid, payload });
        } else {
            self.worker.send(WorkerCommand::CreateGarminGear(payload));
        }
    }

    pub fn set_garmin_gear_status(&mut self, uuid: String, retire: bool) {
        if self.garmin_gear_mutating {
            return;
        }
        if retire && self.settings.default_garmin_gear_id.as_deref() == Some(uuid.as_str()) {
            self.settings.default_garmin_gear_id = None;
            self.save_settings();
        }
        self.garmin_gear_mutating = true;
        self.worker.send(WorkerCommand::SetGarminGearStatus {
            uuid,
            status: if retire { "RETIRED" } else { "ACTIVE" }.to_owned(),
        });
    }

    pub fn delete_garmin_gear(&mut self, uuid: String) {
        if self.garmin_gear_mutating {
            return;
        }
        self.garmin_gear_mutating = true;
        self.worker.send(WorkerCommand::DeleteGarminGear { uuid });
    }

    pub fn set_default_garmin_gear(&mut self, id: Option<String>) {
        self.settings.default_garmin_gear_id = id;
        self.save_settings();
    }

    pub fn set_default_strava_gear(&mut self, id: Option<String>) {
        self.settings.default_strava_gear_id = id;
        self.save_settings();
    }

    pub fn open_url(&mut self, url: &str) {
        if let Err(err) = std::process::Command::new("xdg-open")
            .arg(url)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
        {
            self.set_banner(
                BannerKind::Error,
                "Could Not Open Link",
                format!("Failed to launch browser via xdg-open: {err}"),
            );
        }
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
        self.show_batch_edit = false;
        self.editing_metadata = self.effective_metadata(sha256);
        let switched = self.editing_ride_sha.as_deref() != Some(sha256);
        self.editing_ride_sha = Some(sha256.to_owned());
        if switched {
            self.edit_sheet_tab = EditSheetTab::Details;
            self.telemetry_stream = TelemetryStream::Speed;
            self.clear_inspected_telemetry();
            self.ensure_inspected_telemetry(sha256);
        }
    }

    pub fn close_ride_editor(&mut self) {
        self.editing_ride_sha = None;
        self.clear_inspected_telemetry();
    }

    pub fn clear_inspected_telemetry(&mut self) {
        self.inspected_telemetry_sha = None;
        self.inspected_telemetry = None;
        self.inspected_telemetry_loading = false;
        self.inspected_telemetry_error = None;
        self.pending_map_tiles.clear();
        self.map_tile_textures.clear();
        self.map_tile_requested.clear();
    }

    pub fn ensure_inspected_telemetry(&mut self, sha256: &str) {
        if self.inspected_telemetry_sha.as_deref() == Some(sha256)
            && (self.inspected_telemetry.is_some() || self.inspected_telemetry_loading)
        {
            return;
        }
        let Some(ride) = self.find_activity(sha256).cloned() else {
            return;
        };
        self.inspected_telemetry_sha = Some(sha256.to_owned());
        self.inspected_telemetry = None;
        self.inspected_telemetry_error = None;
        self.inspected_telemetry_loading = true;
        self.worker
            .inspect_activity_async(sha256.to_owned(), ride.path);
    }

    pub fn request_map_tiles(&mut self, keys: &[TileKey]) {
        if self.map_tile_textures.len() > 48 {
            self.map_tile_textures.retain(|k, _| keys.contains(k));
            self.map_tile_requested
                .retain(|k| keys.contains(k) || self.map_tile_textures.contains_key(k));
        }
        let missing: Vec<TileKey> = keys
            .iter()
            .copied()
            .filter(|k| {
                !self.map_tile_textures.contains_key(k)
                    && !self.pending_map_tiles.contains_key(k)
                    && self.map_tile_requested.insert(*k)
            })
            .collect();
        if !missing.is_empty() {
            self.worker
                .fetch_map_tiles_async(self.dirs.cache.clone(), missing);
        }
    }

    pub fn map_tile_texture(
        &mut self,
        ctx: &egui::Context,
        key: TileKey,
    ) -> Option<egui::TextureId> {
        if let Some(decoded) = self.pending_map_tiles.remove(&key) {
            let color_image = egui::ColorImage::from_rgba_unmultiplied(
                [decoded.width, decoded.height],
                &decoded.rgba,
            );
            let name = format!(
                "map-tile-{}-{}-{}-{}",
                key.layer.cache_slug(),
                key.coord.z,
                key.coord.x,
                key.coord.y
            );
            let handle = ctx.load_texture(name, color_image, egui::TextureOptions::LINEAR);
            self.map_tile_textures.insert(key, handle);
        }
        self.map_tile_textures.get(&key).map(|h| h.id())
    }

    #[cfg(test)]
    pub fn insert_map_tile(&mut self, key: TileKey, tile: DecodedTile) {
        self.pending_map_tiles.insert(key, tile);
    }

    pub fn export_activity_gpx(&mut self, sha256: &str) {
        if self.gpx_export_in_progress {
            return;
        }
        let Some(ride) = self.find_activity(sha256).cloned() else {
            return;
        };
        let meta = self.effective_metadata(sha256);
        let title = if !meta.title.trim().is_empty() {
            meta.title.trim().to_owned()
        } else {
            std::path::Path::new(&ride.filename)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("activity")
                .to_owned()
        };
        let suggested_name = format!("{title}.gpx");
        let sport = ActivityIcon::for_activity(
            Some(meta.sport_type.as_str()),
            &ride.sport,
            meta.trainer,
            meta.commute,
        )
        .label()
        .to_owned();
        self.gpx_export_in_progress = true;
        self.worker
            .export_gpx_async(ride.path, suggested_name, title, sport);
    }

    pub fn open_batch_editor(&mut self) {
        if self.selected_rides.len() < 2 {
            return;
        }
        self.editing_ride_sha = None;
        let mut state = BatchEditState::default();
        if !self.settings.default_title_template.trim().is_empty() {
            state.title_template = self.settings.default_title_template.clone();
        }
        self.batch_edit = state;
        self.show_batch_edit = true;
    }

    pub fn apply_batch_editor(&mut self) {
        if !self.batch_edit.has_any_change() {
            self.show_batch_edit = false;
            return;
        }
        let shas: Vec<String> = self.selected_rides.iter().cloned().collect();
        let mut updated = 0usize;
        for sha in shas {
            let Some(activity) = self.find_activity(&sha).cloned() else {
                continue;
            };
            let mut meta = self.effective_metadata(&sha);

            if self.batch_edit.set_sport_type {
                let kind = ActivityIcon::from_code(&self.batch_edit.sport_type)
                    .unwrap_or(ActivityIcon::RoadCycling);
                if self.batch_edit.apply_sport_defaults {
                    workflows::apply_sport_defaults_to_draft(&mut meta, &self.settings, kind);
                } else {
                    meta.sport_type = kind.code().to_owned();
                }
            }
            if self.batch_edit.set_garmin_gear {
                meta.garmin_gear_id = self.batch_edit.garmin_gear_id.clone();
            }
            if self.batch_edit.set_strava_gear {
                meta.strava_gear_id = self.batch_edit.strava_gear_id.clone();
            }
            if self.batch_edit.set_commute {
                meta.commute = self.batch_edit.commute;
            }
            if self.batch_edit.set_trainer {
                meta.trainer = self.batch_edit.trainer;
            }
            if self.batch_edit.set_title_template {
                let kind = ActivityIcon::for_activity(
                    Some(meta.sport_type.as_str()),
                    &activity.sport,
                    meta.trainer,
                    meta.commute,
                );
                meta.title = workflows::render_title_template(
                    &self.batch_edit.title_template,
                    activity.started_at,
                    activity.distance_m,
                    kind,
                    self.settings.imperial_units,
                );
            }

            self.ledger.set_draft(sha, meta);
            updated += 1;
        }
        self.show_batch_edit = false;
        if updated > 0 {
            self.save_ledger();
            self.set_banner(
                BannerKind::Success,
                "Batch Update Applied",
                format!("Updated details for {updated} selected activities."),
            );
        }
    }

    pub fn save_ride_editor(&mut self) {
        if let Some(sha) = self.editing_ride_sha.take() {
            let mut draft = self.editing_metadata.clone();
            draft.title = draft.title.trim().to_owned();
            draft.description = draft.description.trim().to_owned();
            self.ledger.set_draft(sha, draft);
            self.save_ledger();
        }
        self.clear_inspected_telemetry();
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
        self.open_folder(dir);
    }

    pub fn open_folder(&mut self, dir: &std::path::Path) {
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

    pub fn open_backup_archive_folder(&mut self) {
        let dir = self.effective_backup_dir();
        if let Err(err) = std::fs::create_dir_all(&dir) {
            self.set_banner(
                BannerKind::Error,
                "Could Not Create Archive Folder",
                format!("Failed to create {}: {err}", dir.display()),
            );
            return;
        }
        if let Err(err) = std::process::Command::new("xdg-open")
            .arg(&dir)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
        {
            self.set_banner(
                BannerKind::Error,
                "Could Not Open Archive Folder",
                format!("Failed to launch xdg-open: {err}"),
            );
        }
    }

    pub fn backup_all_on_device(&mut self) {
        if self.backup_in_progress || self.delete_in_progress {
            return;
        }
        if !matches!(self.device_state, DeviceState::Connected(_)) {
            self.set_banner(
                BannerKind::Info,
                "No Device Connected",
                "Connect your Garmin Edge before backing up activities.",
            );
            return;
        }
        if self.activities.is_empty() {
            self.set_banner(
                BannerKind::Info,
                "No Activities to Back Up",
                "No .fit activity files were found on the connected device.",
            );
            return;
        }
        self.backup_in_progress = true;
        let archive_root = self.effective_backup_dir();
        self.worker
            .backup_activities_async(self.activities.clone(), archive_root, false);
    }

    pub fn backup_selected_activities(&mut self) {
        if self.backup_in_progress || self.delete_in_progress {
            return;
        }
        let selected: Vec<ActivityFile> = self
            .activities
            .iter()
            .filter(|r| self.selected_rides.contains(&r.sha256))
            .cloned()
            .collect();
        if selected.is_empty() {
            return;
        }
        self.backup_in_progress = true;
        let archive_root = self.effective_backup_dir();
        self.worker
            .backup_activities_async(selected, archive_root, false);
    }

    pub fn delete_selected_from_device(&mut self) {
        if self.delete_in_progress || self.backup_in_progress || self.sync_progress.is_some() {
            return;
        }
        let targets: Vec<(ActivityFile, Option<PathBuf>)> = self
            .activities
            .iter()
            .filter(|r| self.selected_rides.contains(&r.sha256))
            .map(|r| {
                let existing = self
                    .ledger
                    .get_backup(&r.sha256)
                    .map(|b| PathBuf::from(&b.backup_path));
                (r.clone(), existing)
            })
            .collect();
        if targets.is_empty() {
            return;
        }
        self.delete_in_progress = true;
        let archive_root = self.effective_backup_dir();
        self.worker
            .delete_activities_async(targets, archive_root, true);
    }

    pub fn prune_synced_from_device(&mut self) {
        if self.delete_in_progress || self.backup_in_progress || self.sync_progress.is_some() {
            return;
        }
        let targets: Vec<(ActivityFile, Option<PathBuf>)> = self
            .prune_candidates()
            .into_iter()
            .map(|r| {
                let existing = self
                    .ledger
                    .get_backup(&r.sha256)
                    .map(|b| PathBuf::from(&b.backup_path));
                (r.clone(), existing)
            })
            .collect();
        if targets.is_empty() {
            self.set_banner(
                BannerKind::Info,
                "Nothing to Prune",
                "No synced activities on the device match the selected age threshold.",
            );
            return;
        }
        self.delete_in_progress = true;
        let archive_root = self.effective_backup_dir();
        self.worker
            .delete_activities_async(targets, archive_root, true);
    }

    pub fn pick_course_files(&mut self) {
        if self.course_picker_open || self.course_transfer_in_progress {
            return;
        }
        if !matches!(self.device_state, DeviceState::Connected(_)) {
            self.set_banner(
                BannerKind::Warning,
                "No Device Connected",
                "Connect your Garmin Edge before sending course files.",
            );
            return;
        }
        self.course_picker_open = true;
        self.worker.pick_course_files_async();
    }

    pub fn send_course_paths(&mut self, paths: Vec<PathBuf>) {
        if paths.is_empty() || self.course_transfer_in_progress {
            return;
        }
        let DeviceState::Connected(dev) = self.device_state.clone() else {
            self.set_banner(
                BannerKind::Warning,
                "No Device Connected",
                "Connect your Garmin Edge before dropping course files.",
            );
            return;
        };
        self.course_transfer_in_progress = true;
        self.worker.send_courses_async(dev, paths);
    }

    pub fn delete_course_file(&mut self, path: PathBuf) {
        if self.course_transfer_in_progress {
            return;
        }
        let DeviceState::Connected(dev) = self.device_state.clone() else {
            return;
        };
        self.course_transfer_in_progress = true;
        self.worker.delete_course_async(dev, path);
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

    /// Switches to `tab` while remembering the last non-Settings section so
    /// toggling Settings off returns the user to where they were.
    pub fn navigate_to(&mut self, tab: ActiveTab) {
        if tab == ActiveTab::Settings {
            if self.active_tab != ActiveTab::Settings {
                self.last_non_settings_tab = self.active_tab;
            }
        } else {
            self.last_non_settings_tab = tab;
        }
        self.active_tab = tab;
    }

    /// Toggles the Settings view on or off, returning to the user's previous
    /// section when toggled off.
    pub fn toggle_settings(&mut self) {
        if self.active_tab == ActiveTab::Settings {
            self.active_tab = match self.last_non_settings_tab {
                ActiveTab::Settings => ActiveTab::Rides,
                other => other,
            };
        } else {
            self.last_non_settings_tab = self.active_tab;
            self.active_tab = ActiveTab::Settings;
        }
    }

    fn ensure_sync_destination_ready(&mut self) -> bool {
        if !self.settings.sync_garmin_enabled && !self.settings.sync_strava_enabled {
            self.set_banner(
                BannerKind::Warning,
                "No Sync Destinations Enabled",
                "Enable Garmin Connect or Direct Strava Sync in Settings before uploading.",
            );
            self.navigate_to(ActiveTab::Settings);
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
        self.navigate_to(ActiveTab::Settings);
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
            .active_activities()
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
        let active: Vec<ActivityFile> = self.active_activities().to_vec();
        for ride in &active {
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
            .active_activities()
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

    pub fn mount_detected_device(&mut self, target: MountTarget) {
        if self.mount_in_progress {
            return;
        }
        self.suppress_automount_until_disconnect = false;
        self.mount_in_progress = true;
        self.worker.mount_device_async(target);
    }

    pub fn eject_current_device(&mut self) {
        if self.eject_in_progress
            || self.sync_progress.is_some()
            || self.backup_in_progress
            || self.delete_in_progress
            || self.course_transfer_in_progress
        {
            return;
        }
        if let DeviceState::Connected(dev) = self.device_state.clone() {
            if dev.is_custom_dir() {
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
        let device_busy = syncing
            || self.backup_in_progress
            || self.delete_in_progress
            || self.course_transfer_in_progress;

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
                    !dev.is_custom_dir() && !device_busy,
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
        // Release GPU texture handles, theme transition state, and transient
        // auth/dialog buffers while resident in the system tray.
        self.garmin_avatar_texture = None;
        self.garmin_avatar_loaded_path = None;
        self.map_tile_textures.clear();
        self.pending_map_tiles.clear();
        self.map_tile_requested.clear();
        self.themes.reset_window();
        self.login_password.clear();
        self.mfa_code.clear();
        self.op_candidates.clear();
        self.op_candidates.shrink_to_fit();
        self.op_active_item = None;
        self.context_menu_ride_sha = None;
        self.close_ride_editor();
        self.show_batch_edit = false;
        self.show_shortcuts_dialog = false;
        self.archive_activities.clear();
        self.archive_activities.shrink_to_fit();
        self.archive_loaded_dir = None;
        self.archive_loading = false;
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
