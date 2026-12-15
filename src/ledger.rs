//! Persistent sync ledger (tracks already-uploaded FIT hashes) and app settings.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use chrono::{DateTime, Utc};
use fastframe_file::{Access, Writer};
use fastframe_shell::window::Geometry;
use serde::{Deserialize, Serialize};

/// Serde-serializable mirror of `fastframe_shell::window::Geometry`.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub struct SavedGeometry {
    pub size: Option<[f32; 2]>,
    pub position: Option<[f32; 2]>,
    #[serde(default)]
    pub maximized: bool,
}

impl From<Geometry> for SavedGeometry {
    fn from(g: Geometry) -> Self {
        Self {
            size: g.size,
            position: g.position,
            maximized: g.maximized,
        }
    }
}

impl From<SavedGeometry> for Geometry {
    fn from(g: SavedGeometry) -> Self {
        Self {
            size: g.size,
            position: g.position,
            maximized: g.maximized,
        }
    }
}

/// How an activity became marked as synced in the local ledger.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SyncSource {
    /// Uploaded directly by EdgeSync.
    #[default]
    Uploaded,
    /// Garmin Connect reported this activity already existed when uploading.
    Duplicate,
    /// Matched against an existing Garmin Connect activity via Reconcile.
    Reconciled,
    /// Marked as already synced locally by the user.
    Manual,
}

/// One uploaded or reconciled activity entry in the local sync ledger.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SyncedEntry {
    pub filename: String,
    pub uploaded_at: DateTime<Utc>,
    #[serde(default)]
    pub activity_id: Option<String>,
    #[serde(default)]
    pub duplicate: bool,
    #[serde(default)]
    pub source: Option<SyncSource>,
}

impl SyncedEntry {
    /// Resolves the effective `SyncSource` (preserving backwards compatibility with older ledgers).
    #[must_use]
    pub fn effective_source(&self) -> SyncSource {
        if let Some(src) = self.source {
            return src;
        }
        if self.duplicate {
            SyncSource::Duplicate
        } else {
            SyncSource::Uploaded
        }
    }
}

/// Rich Garmin Connect profile metadata fetched from `/userprofile-service/socialProfile`.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct GarminProfile {
    pub display_name: String,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub location: Option<String>,
    #[serde(default)]
    pub user_level: Option<u32>,
    #[serde(default)]
    pub avatar_path: Option<String>,
}

/// A bike or piece of equipment loaded from Garmin Connect or Strava.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct GearItem {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub primary: bool,
    #[serde(default)]
    pub gear_type: String,
    #[serde(default)]
    pub brand: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub first_use_date: String,
    #[serde(default)]
    pub distance_m: Option<f64>,
    #[serde(default)]
    pub max_distance_m: Option<f64>,
    #[serde(default)]
    pub notes: String,
}

impl GearItem {
    /// Returns `true` if this piece of gear is marked retired on the remote platform.
    #[must_use]
    pub fn is_retired(&self) -> bool {
        self.status.eq_ignore_ascii_case("retired")
    }

    /// Human-readable gear category label (e.g. `"Bike"`, `"Shoes"`, `"Other"`).
    #[must_use]
    pub fn display_type(&self) -> String {
        let raw = self.gear_type.trim();
        if raw.is_empty() {
            return "Gear".to_owned();
        }
        match raw.to_ascii_uppercase().as_str() {
            "BIKE" | "BIKES" | "BICYCLE" | "CYCLING" => "Bike".to_owned(),
            "SHOES" | "SHOE" | "RUNNING_SHOES" => "Shoes".to_owned(),
            "OTHER" => "Other".to_owned(),
            "SWIM" | "SWIMMING" => "Swim".to_owned(),
            "SNOW" | "SKIS" | "SKI" | "SNOWBOARD" => "Snow".to_owned(),
            other => {
                let lower = other.replace('_', " ").to_ascii_lowercase();
                let mut chars = lower.chars();
                match chars.next() {
                    Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
                    None => "Gear".to_owned(),
                }
            }
        }
    }

    /// Combined brand and model display string (or `"—"` if neither is set).
    #[must_use]
    pub fn brand_model(&self) -> String {
        let b = self.brand.trim();
        let m = self.model.trim();
        match (b.is_empty(), m.is_empty()) {
            (false, false) => {
                if m.to_ascii_lowercase().starts_with(&b.to_ascii_lowercase()) {
                    m.to_owned()
                } else {
                    format!("{b} {m}")
                }
            }
            (false, true) => b.to_owned(),
            (true, false) => m.to_owned(),
            (true, true) => "—".to_owned(),
        }
    }
}

/// Editable ride metadata stored locally before syncing to Garmin Connect and/or Strava.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct RideMetadata {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_sport_type")]
    pub sport_type: String,
    #[serde(default)]
    pub garmin_gear_id: Option<String>,
    #[serde(default)]
    pub strava_gear_id: Option<String>,
    #[serde(default)]
    pub commute: bool,
    #[serde(default)]
    pub trainer: bool,
}

impl Default for RideMetadata {
    fn default() -> Self {
        Self {
            title: String::new(),
            description: String::new(),
            sport_type: default_sport_type(),
            garmin_gear_id: None,
            strava_gear_id: None,
            commute: false,
            trainer: false,
        }
    }
}

impl RideMetadata {
    /// Whether any non-default metadata has been entered for this ride.
    #[must_use]
    pub fn has_custom_values(&self) -> bool {
        !self.title.trim().is_empty()
            || !self.description.trim().is_empty()
            || self.sport_type != "Ride"
            || self.garmin_gear_id.is_some()
            || self.strava_gear_id.is_some()
            || self.commute
            || self.trainer
    }
}

fn default_sport_type() -> String {
    "Ride".to_owned()
}

/// Record of a verified local `.fit` backup copy in the user's archive folder.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct BackupEntry {
    pub filename: String,
    pub backup_path: String,
    pub backed_up_at: DateTime<Utc>,
    #[serde(default)]
    pub started_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub distance_m: Option<f64>,
    #[serde(default)]
    pub ascent_m: Option<f64>,
    #[serde(default)]
    pub duration_secs: Option<f64>,
}

/// Per-sport default equipment, title template, and flags applied to new activities
/// or when switching Activity Type in the editor.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SportDefaults {
    #[serde(default)]
    pub garmin_gear_id: Option<String>,
    #[serde(default)]
    pub strava_gear_id: Option<String>,
    #[serde(default)]
    pub title_template: Option<String>,
    #[serde(default)]
    pub commute: bool,
    #[serde(default)]
    pub trainer: bool,
}

impl SportDefaults {
    /// Whether this rule carries no overrides and can be pruned from settings.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.garmin_gear_id.is_none()
            && self.strava_gear_id.is_none()
            && self
                .title_template
                .as_deref()
                .is_none_or(|t| t.trim().is_empty())
            && !self.commute
            && !self.trainer
    }
}

/// Persistent ledger keyed by `.fit` SHA-256 hex digest.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SyncLedger {
    /// Rides synced to Garmin Connect.
    #[serde(default)]
    pub entries: BTreeMap<String, SyncedEntry>,
    /// Rides synced directly to Strava via Strava API v3.
    #[serde(default)]
    pub strava_entries: BTreeMap<String, SyncedEntry>,
    /// Pre-sync ride metadata drafts (title, description, gear, sport type).
    #[serde(default)]
    pub metadata_drafts: BTreeMap<String, RideMetadata>,
    /// Verified local backup copies of `.fit` files keyed by SHA-256.
    #[serde(default)]
    pub backed_up: BTreeMap<String, BackupEntry>,
}

impl SyncLedger {
    /// Loads the ledger from disk, falling back to an empty ledger if absent or unreadable.
    #[must_use]
    pub fn load(path: &Path) -> Self {
        fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    /// Returns `true` if a file with `sha256` has been synced to Garmin Connect.
    #[must_use]
    pub fn is_synced(&self, sha256: &str) -> bool {
        self.entries.contains_key(sha256)
    }

    /// Returns `true` if a file with `sha256` has been synced directly to Strava.
    #[must_use]
    pub fn is_strava_synced(&self, sha256: &str) -> bool {
        self.strava_entries.contains_key(sha256)
    }

    /// Returns `true` if every enabled destination already has this ride.
    #[must_use]
    pub fn is_synced_for(&self, sha256: &str, garmin_enabled: bool, strava_enabled: bool) -> bool {
        let garmin_ok = !garmin_enabled || self.is_synced(sha256);
        let strava_ok = !strava_enabled || self.is_strava_synced(sha256);
        (garmin_enabled || strava_enabled) && garmin_ok && strava_ok
    }

    /// Returns the Garmin Connect ledger entry for `sha256`, if present.
    #[must_use]
    pub fn get(&self, sha256: &str) -> Option<&SyncedEntry> {
        self.entries.get(sha256)
    }

    /// Returns the Strava ledger entry for `sha256`, if present.
    #[must_use]
    pub fn get_strava(&self, sha256: &str) -> Option<&SyncedEntry> {
        self.strava_entries.get(sha256)
    }

    /// Marks `sha256` as synced to Garmin Connect from an upload response.
    pub fn record(
        &mut self,
        sha256: String,
        filename: String,
        activity_id: Option<String>,
        duplicate: bool,
    ) {
        let source = if duplicate {
            SyncSource::Duplicate
        } else {
            SyncSource::Uploaded
        };
        self.record_with_source(sha256, filename, activity_id, source);
    }

    /// Marks `sha256` as synced to Garmin Connect with an explicit `SyncSource`.
    pub fn record_with_source(
        &mut self,
        sha256: String,
        filename: String,
        activity_id: Option<String>,
        source: SyncSource,
    ) {
        self.entries.insert(
            sha256,
            SyncedEntry {
                filename,
                uploaded_at: Utc::now(),
                activity_id,
                duplicate: matches!(source, SyncSource::Duplicate),
                source: Some(source),
            },
        );
    }

    /// Marks `sha256` as synced directly to Strava.
    pub fn record_strava(
        &mut self,
        sha256: String,
        filename: String,
        activity_id: Option<String>,
        source: SyncSource,
    ) {
        self.strava_entries.insert(
            sha256,
            SyncedEntry {
                filename,
                uploaded_at: Utc::now(),
                activity_id,
                duplicate: matches!(source, SyncSource::Duplicate),
                source: Some(source),
            },
        );
    }

    /// Removes `sha256` from both Garmin and Strava ledgers so the ride can be re-uploaded.
    pub fn forget(&mut self, sha256: &str) -> bool {
        let a = self.entries.remove(sha256).is_some();
        let b = self.strava_entries.remove(sha256).is_some();
        a || b
    }

    /// Returns the stored pre-sync metadata draft for `sha256`, if any.
    #[must_use]
    pub fn get_draft(&self, sha256: &str) -> Option<&RideMetadata> {
        self.metadata_drafts.get(sha256)
    }

    /// Saves or clears a pre-sync metadata draft for `sha256`.
    pub fn set_draft(&mut self, sha256: String, draft: RideMetadata) {
        if draft.has_custom_values() {
            self.metadata_drafts.insert(sha256, draft);
        } else {
            self.metadata_drafts.remove(&sha256);
        }
    }

    /// Returns the local backup entry for `sha256`, if recorded.
    #[must_use]
    pub fn get_backup(&self, sha256: &str) -> Option<&BackupEntry> {
        self.backed_up.get(sha256)
    }

    /// Returns `true` if `sha256` has a recorded local backup whose file still exists on disk.
    #[must_use]
    pub fn is_backed_up(&self, sha256: &str) -> bool {
        self.backed_up
            .get(sha256)
            .is_some_and(|e| Path::new(&e.backup_path).is_file())
    }

    /// Records a verified local backup copy for `sha256`, preserving any cached
    /// activity metrics when refreshing an existing entry.
    pub fn record_backup(&mut self, sha256: String, filename: String, backup_path: &Path) {
        let prev = self.backed_up.get(&sha256).cloned();
        self.backed_up.insert(
            sha256,
            BackupEntry {
                filename,
                backup_path: backup_path.to_string_lossy().into_owned(),
                backed_up_at: Utc::now(),
                started_at: prev.as_ref().and_then(|p| p.started_at),
                distance_m: prev.as_ref().and_then(|p| p.distance_m),
                ascent_m: prev.as_ref().and_then(|p| p.ascent_m),
                duration_secs: prev.as_ref().and_then(|p| p.duration_secs),
            },
        );
    }

    /// Backfills cached metrics on a `BackupEntry` so Monthly / YTD summaries stay
    /// accurate even after the `.fit` file is pruned from the Garmin Edge.
    /// Returns `true` if the entry changed.
    pub fn update_backup_metrics(&mut self, act: &crate::fit::ActivityFile) -> bool {
        let Some(entry) = self.backed_up.get_mut(&act.sha256) else {
            return false;
        };
        let mut changed = false;
        if entry.started_at != act.started_at && act.started_at.is_some() {
            entry.started_at = act.started_at;
            changed = true;
        }
        if entry.distance_m != act.distance_m && act.distance_m.is_some() {
            entry.distance_m = act.distance_m;
            changed = true;
        }
        if entry.ascent_m != act.ascent_m && act.ascent_m.is_some() {
            entry.ascent_m = act.ascent_m;
            changed = true;
        }
        if entry.duration_secs != act.duration_secs && act.duration_secs.is_some() {
            entry.duration_secs = act.duration_secs;
            changed = true;
        }
        changed
    }

    /// Queues an atomic background save using `fastframe-file`.
    pub fn save_async(&self, writer: &Writer, path: &Path) {
        if let Ok(json) = serde_json::to_vec_pretty(self) {
            writer.write(path, json, Access::Private);
        }
    }
}

/// Persistent user preferences stored in `$XDG_CONFIG_HOME/edgesync/settings.json`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AppSettings {
    /// Sync rides to Garmin Connect (enabled by default).
    #[serde(default = "default_true")]
    pub sync_garmin_enabled: bool,
    /// Sync rides directly to Strava via Strava API v3.
    #[serde(default)]
    pub sync_strava_enabled: bool,
    /// Default Garmin gear UUID applied to new rides unless overridden per-ride.
    #[serde(default)]
    pub default_garmin_gear_id: Option<String>,
    /// Default Strava bike ID applied to new rides unless overridden per-ride.
    #[serde(default)]
    pub default_strava_gear_id: Option<String>,
    /// Global activity title template applied to new untitled activities (e.g. `{time_of_day} {sport}`).
    #[serde(default)]
    pub default_title_template: String,
    /// Per-sport default equipment, title template, and flags keyed by `ActivityIcon::code()`.
    #[serde(default)]
    pub per_sport_defaults: BTreeMap<String, SportDefaults>,
    /// Automatically mount detected Garmin Edge USB Mass Storage / MTP devices on connect.
    #[serde(default = "default_true")]
    pub auto_mount_device: bool,
    /// Automatically start syncing unsynced rides when the Edge is plugged in.
    #[serde(default)]
    pub auto_sync: bool,
    /// Automatically check Garmin Connect on launch so rides already uploaded elsewhere
    /// are marked as On Garmin without re-uploading.
    #[serde(default)]
    pub auto_reconcile_on_launch: bool,
    /// Send a desktop notification when the Edge 500 is connected or finishes syncing.
    #[serde(default = "default_true")]
    pub notify_on_connect: bool,
    /// Display miles and mph instead of kilometers and km/h.
    #[serde(default)]
    pub imperial_units: bool,
    /// Keep running in the system tray when the main window is closed.
    #[serde(default = "default_true")]
    pub minimize_to_tray: bool,
    /// Optional custom mount/folder path for testing or non-standard mounts.
    #[serde(default)]
    pub custom_device_dir: String,
    /// Automatically mirror detected `.fit` files into the local backup archive.
    #[serde(default = "default_true")]
    pub auto_backup_enabled: bool,
    /// Optional custom local backup archive directory (blank uses default archive folder).
    #[serde(default)]
    pub backup_dir: String,
    /// Default age threshold (in days) for the Free Up Space / Prune Synced dialog.
    #[serde(default = "default_prune_days")]
    pub prune_older_than_days: u32,
    /// Follow the active Omarchy / system theme automatically.
    #[serde(default = "default_true")]
    pub follow_system_theme: bool,
    /// Preferred mode when not following system theme (`true` = dark, `false` = light).
    #[serde(default = "default_true")]
    pub dark_mode: bool,
    /// Selected custom palette filename (e.g. `"Tokyo Night.json"` or `"Catppuccin Latte.json"`),
    /// or `None` to use EdgeSync's built-in Default Dark / Default Light palette.
    #[serde(default)]
    pub custom_theme: Option<String>,
    /// Remembered window size, position, and maximized state.
    #[serde(default)]
    pub geometry: SavedGeometry,
    /// Remembered UI zoom factor.
    #[serde(default = "default_zoom")]
    pub zoom: f32,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            sync_garmin_enabled: true,
            sync_strava_enabled: false,
            default_garmin_gear_id: None,
            default_strava_gear_id: None,
            default_title_template: String::new(),
            per_sport_defaults: BTreeMap::new(),
            auto_mount_device: true,
            auto_sync: false,
            auto_reconcile_on_launch: false,
            notify_on_connect: true,
            imperial_units: false,
            minimize_to_tray: true,
            custom_device_dir: String::new(),
            auto_backup_enabled: true,
            backup_dir: String::new(),
            prune_older_than_days: default_prune_days(),
            follow_system_theme: true,
            dark_mode: true,
            custom_theme: None,
            geometry: SavedGeometry::default(),
            zoom: 1.0,
        }
    }
}

impl AppSettings {
    /// Loads settings from disk, falling back to defaults.
    #[must_use]
    pub fn load(path: &Path) -> Self {
        fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    /// Returns the custom device directory if non-empty.
    #[must_use]
    pub fn custom_device_path(&self) -> Option<&Path> {
        let trimmed = self.custom_device_dir.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(Path::new(trimmed))
        }
    }

    /// Resolves the effective local backup archive directory, falling back to `default_dir`.
    #[must_use]
    pub fn effective_backup_dir(&self, default_dir: &Path) -> std::path::PathBuf {
        let trimmed = self.backup_dir.trim();
        if trimmed.is_empty() {
            default_dir.to_path_buf()
        } else {
            std::path::PathBuf::from(trimmed)
        }
    }

    /// Queues an atomic background save using `fastframe-file`.
    pub fn save_async(&self, writer: &Writer, path: &Path) {
        if let Ok(json) = serde_json::to_vec_pretty(self) {
            writer.write(path, json, Access::Default);
        }
    }
}

fn default_true() -> bool {
    true
}

fn default_zoom() -> f32 {
    1.0
}

fn default_prune_days() -> u32 {
    30
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ledger_records_and_forgets() {
        let mut ledger = SyncLedger::default();
        assert!(!ledger.is_synced("abc"));
        ledger.record("abc".into(), "ride.fit".into(), Some("12345".into()), false);
        assert!(ledger.is_synced("abc"));
        assert_eq!(
            ledger.get("abc").unwrap().activity_id.as_deref(),
            Some("12345")
        );
        assert!(ledger.forget("abc"));
        assert!(!ledger.is_synced("abc"));
    }

    #[test]
    fn ledger_tracks_dual_destinations_and_drafts() {
        let mut ledger = SyncLedger::default();
        assert!(!ledger.is_synced_for("r1", true, false));
        assert!(!ledger.is_synced_for("r1", true, true));
        assert!(!ledger.is_synced_for("r1", false, false));

        ledger.record("r1".into(), "ride1.fit".into(), Some("g1".into()), false);
        assert!(ledger.is_synced_for("r1", true, false));
        assert!(!ledger.is_synced_for("r1", true, true));
        assert!(!ledger.is_synced_for("r1", false, true));

        ledger.record_strava(
            "r1".into(),
            "ride1.fit".into(),
            Some("s1".into()),
            SyncSource::Uploaded,
        );
        assert!(ledger.is_synced_for("r1", true, true));
        assert!(ledger.is_synced_for("r1", false, true));

        let draft = RideMetadata {
            title: "Valley Loop".into(),
            description: "Windy climb".into(),
            sport_type: "GravelRide".into(),
            garmin_gear_id: Some("uuid-1".into()),
            strava_gear_id: Some("b12345".into()),
            commute: true,
            trainer: false,
        };
        ledger.set_draft("r1".into(), draft.clone());
        assert_eq!(ledger.get_draft("r1"), Some(&draft));

        // Resetting to default removes the draft entry.
        ledger.set_draft("r1".into(), RideMetadata::default());
        assert_eq!(ledger.get_draft("r1"), None);

        // Forget clears both Garmin and Strava records.
        assert!(ledger.forget("r1"));
        assert!(!ledger.is_synced("r1"));
        assert!(!ledger.is_strava_synced("r1"));
    }

    #[test]
    fn settings_roundtrip() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("settings.json");
        let default_settings = AppSettings::default();
        assert!(default_settings.sync_garmin_enabled);
        assert!(!default_settings.sync_strava_enabled);

        let settings = AppSettings {
            auto_sync: true,
            imperial_units: true,
            custom_device_dir: "/tmp/garmin".into(),
            sync_strava_enabled: true,
            default_garmin_gear_id: Some("garmin-bike-1".into()),
            default_strava_gear_id: Some("b98765".into()),
            ..Default::default()
        };
        let json = serde_json::to_string_pretty(&settings).expect("serialize");
        fs::write(&path, json).expect("write");
        let loaded = AppSettings::load(&path);
        assert!(loaded.sync_garmin_enabled);
        assert!(loaded.sync_strava_enabled);
        assert!(loaded.auto_sync);
        assert!(loaded.imperial_units);
        assert_eq!(
            loaded.default_garmin_gear_id.as_deref(),
            Some("garmin-bike-1")
        );
        assert_eq!(loaded.default_strava_gear_id.as_deref(), Some("b98765"));
        assert_eq!(loaded.custom_device_path(), Some(Path::new("/tmp/garmin")));
    }

    #[test]
    fn gear_item_helpers_format_types_models_and_retired_state() {
        let active = GearItem {
            id: "u1".into(),
            name: "36\" Distance Unicycle".into(),
            gear_type: "BIKE".into(),
            brand: "Nimbus".into(),
            model: "Oracle 36".into(),
            status: "ACTIVE".into(),
            ..Default::default()
        };
        assert!(!active.is_retired());
        assert_eq!(active.display_type(), "Bike");
        assert_eq!(active.brand_model(), "Nimbus Oracle 36");

        let retired = GearItem {
            id: "u2".into(),
            name: "Old MUni".into(),
            gear_type: "OTHER".into(),
            brand: "Kris Holm".into(),
            model: "Kris Holm 24".into(),
            status: "RETIRED".into(),
            ..Default::default()
        };
        assert!(retired.is_retired());
        assert_eq!(retired.display_type(), "Other");
        assert_eq!(retired.brand_model(), "Kris Holm 24");
    }
}
