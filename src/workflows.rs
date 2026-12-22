//! Faster daily sync workflow helpers:
//! - Activity title template rendering (`{time_of_day}`, `{sport}`, `{day}`, `{date}`, `{distance}`)
//! - Per-sport metadata defaults resolution
//! - Monthly & Year-to-Date (YTD) summary aggregation across device + local archive
//! - Linux `systemd --user` tray autostart (`edgesync --tray`)

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use chrono::{DateTime, Datelike, Local, Timelike, Utc};

use crate::activity_icons::ActivityIcon;
use crate::fit::{self, ActivityFile};
use crate::ledger::{AppSettings, BackupEntry, RideMetadata, SportDefaults};

/// Quick status filter for the Activities table toolbar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ActivityStatusFilter {
    #[default]
    All,
    New,
    Synced,
    Failed,
}

impl ActivityStatusFilter {
    pub const ALL: &'static [Self] = &[Self::All, Self::New, Self::Synced, Self::Failed];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::New => "New",
            Self::Synced => "Synced",
            Self::Failed => "Errors",
        }
    }
}

/// Built-in title template presets offered in Settings and Batch Edit.
pub const TITLE_TEMPLATE_PRESETS: &[(&str, &str)] = &[
    ("{time_of_day} {sport}", "Morning Distance Unicycling"),
    ("{day} {sport}", "Saturday Mountain Unicycling"),
    (
        "{time_of_day} {sport} ({distance})",
        "Evening Road Cycling (42.5 km)",
    ),
    ("{date} {sport}", "2026-12-14 Gravel Cycling"),
];

/// State for the Batch Metadata Edit right sheet.
#[derive(Clone, Debug)]
pub struct BatchEditState {
    pub set_sport_type: bool,
    pub sport_type: String,
    pub apply_sport_defaults: bool,
    pub set_garmin_gear: bool,
    pub garmin_gear_id: Option<String>,
    pub set_strava_gear: bool,
    pub strava_gear_id: Option<String>,
    pub set_title_template: bool,
    pub title_template: String,
    pub set_commute: bool,
    pub commute: bool,
    pub set_trainer: bool,
    pub trainer: bool,
}

impl Default for BatchEditState {
    fn default() -> Self {
        Self {
            set_sport_type: false,
            sport_type: ActivityIcon::RoadCycling.code().to_owned(),
            apply_sport_defaults: true,
            set_garmin_gear: false,
            garmin_gear_id: None,
            set_strava_gear: false,
            strava_gear_id: None,
            set_title_template: false,
            title_template: "{time_of_day} {sport}".to_owned(),
            set_commute: false,
            commute: false,
            set_trainer: false,
            trainer: false,
        }
    }
}

impl BatchEditState {
    /// Whether at least one field is enabled for batch update.
    #[must_use]
    pub fn has_any_change(&self) -> bool {
        self.set_sport_type
            || self.set_garmin_gear
            || self.set_strava_gear
            || self.set_title_template
            || self.set_commute
            || self.set_trainer
    }
}

/// Aggregated distance, elevation, duration, and activity count for a time period.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PeriodTotals {
    pub count: usize,
    pub distance_m: f64,
    pub ascent_m: f64,
    pub duration_secs: f64,
}

impl PeriodTotals {
    fn add(&mut self, distance_m: Option<f64>, ascent_m: Option<f64>, duration_secs: Option<f64>) {
        self.count += 1;
        if let Some(d) = distance_m
            && d.is_finite()
            && d > 0.0
        {
            self.distance_m += d;
        }
        if let Some(a) = ascent_m
            && a.is_finite()
            && a > 0.0
        {
            self.ascent_m += a;
        }
        if let Some(t) = duration_secs
            && t.is_finite()
            && t > 0.0
        {
            self.duration_secs += t;
        }
    }
}

/// Current-month and Year-to-Date summaries computed from device + archived activities.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ActivitySummaries {
    pub year: i32,
    pub month: u32,
    pub this_month: PeriodTotals,
    pub ytd: PeriodTotals,
}

/// Computes deduplicated Monthly and YTD summaries from currently visible device
/// activities plus historically backed-up archive entries.
#[must_use]
pub fn compute_activity_summaries(
    device_activities: &[ActivityFile],
    backups: &BTreeMap<String, BackupEntry>,
    now_local: DateTime<Local>,
) -> ActivitySummaries {
    let year = now_local.year();
    let month = now_local.month();
    let mut out = ActivitySummaries {
        year,
        month,
        ..Default::default()
    };

    let mut seen: BTreeSet<&str> = BTreeSet::new();

    for act in device_activities {
        seen.insert(act.sha256.as_str());
        if let Some(ts) = act.started_at {
            let local = ts.with_timezone(&Local);
            if local.year() == year {
                out.ytd.add(act.distance_m, act.ascent_m, act.duration_secs);
                if local.month() == month {
                    out.this_month
                        .add(act.distance_m, act.ascent_m, act.duration_secs);
                }
            }
        }
    }

    for (sha, entry) in backups {
        if seen.contains(sha.as_str()) {
            continue;
        }
        if let Some(ts) = entry.started_at {
            let local = ts.with_timezone(&Local);
            if local.year() == year {
                out.ytd
                    .add(entry.distance_m, entry.ascent_m, entry.duration_secs);
                if local.month() == month {
                    out.this_month
                        .add(entry.distance_m, entry.ascent_m, entry.duration_secs);
                }
            }
        }
    }

    out
}

/// Returns a friendly time-of-day label (`Morning`, `Lunch`, `Afternoon`, `Evening`, `Night`)
/// for a UTC timestamp converted to local time.
#[must_use]
pub fn time_of_day_label(dt: Option<DateTime<Utc>>) -> &'static str {
    let Some(ts) = dt else {
        return "Daily";
    };
    let hour = ts.with_timezone(&Local).hour();
    match hour {
        5..=10 => "Morning",
        11..=13 => "Lunch",
        14..=16 => "Afternoon",
        17..=20 => "Evening",
        _ => "Night",
    }
}

/// Renders an activity title template using tokens:
/// `{time_of_day}`, `{sport}`, `{day}`, `{date}`, `{distance}`.
#[must_use]
pub fn render_title_template(
    template: &str,
    started_at: Option<DateTime<Utc>>,
    distance_m: Option<f64>,
    kind: ActivityIcon,
    imperial: bool,
) -> String {
    let trimmed = template.trim();
    if trimmed.is_empty() {
        return String::new();
    }

    let local_dt = started_at.map(|ts| ts.with_timezone(&Local));
    let day = local_dt
        .map(|d| d.format("%A").to_string())
        .unwrap_or_else(|| "Ride".to_owned());
    let date = local_dt
        .map(|d| d.format("%Y-%m-%d").to_string())
        .unwrap_or_default();
    let distance = distance_m
        .map(|d| fit::format_distance(Some(d), imperial))
        .unwrap_or_default();

    let rendered = trimmed
        .replace("{time_of_day}", time_of_day_label(started_at))
        .replace("{sport}", kind.label())
        .replace("{day}", &day)
        .replace("{date}", &date)
        .replace("{distance}", &distance);

    // Clean up empty parentheses/extra whitespace if an optional token (like distance) was absent.
    rendered
        .replace("()", "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Resolves effective defaults for a given [`ActivityIcon`] by overlaying per-sport
/// rules over global `AppSettings` defaults.
#[must_use]
pub fn resolve_defaults_for_sport(
    settings: &AppSettings,
    kind: ActivityIcon,
    started_at: Option<DateTime<Utc>>,
    distance_m: Option<f64>,
) -> RideMetadata {
    let sport_rule: Option<&SportDefaults> = settings.per_sport_defaults.get(kind.code());

    let garmin_gear_id = sport_rule
        .and_then(|r| r.garmin_gear_id.clone())
        .or_else(|| settings.default_garmin_gear_id.clone());
    let strava_gear_id = sport_rule
        .and_then(|r| r.strava_gear_id.clone())
        .or_else(|| settings.default_strava_gear_id.clone());
    let template = sport_rule
        .and_then(|r| r.title_template.as_deref())
        .filter(|t| !t.trim().is_empty())
        .unwrap_or(settings.default_title_template.as_str());
    let title = render_title_template(
        template,
        started_at,
        distance_m,
        kind,
        settings.imperial_units,
    );

    RideMetadata {
        title,
        description: String::new(),
        sport_type: kind.code().to_owned(),
        garmin_gear_id,
        strava_gear_id,
        commute: sport_rule.is_some_and(|r| r.commute),
        trainer: sport_rule.is_some_and(|r| r.trainer),
    }
}

/// Applies per-sport defaults (equipment & flags) onto an existing editor draft when
/// the user changes the Activity Type in the Edit Activity Details sheet.
pub fn apply_sport_defaults_to_draft(
    draft: &mut RideMetadata,
    settings: &AppSettings,
    kind: ActivityIcon,
) {
    draft.sport_type = kind.code().to_owned();
    if let Some(rule) = settings.per_sport_defaults.get(kind.code()) {
        if let Some(gid) = &rule.garmin_gear_id {
            draft.garmin_gear_id = Some(gid.clone());
        }
        if let Some(sid) = &rule.strava_gear_id {
            draft.strava_gear_id = Some(sid.clone());
        }
        draft.commute = rule.commute;
        draft.trainer = rule.trainer;
    }
}

// -----------------------------------------------------------------------------
// Login tray autostart (`systemd --user` with XDG Autostart fallback)
// -----------------------------------------------------------------------------

const SYSTEMD_UNIT_NAME: &str = "edgesync.service";
const XDG_AUTOSTART_NAME: &str = "edgesync.desktop";

fn xdg_config_home() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
}

/// Returns `~/.config/systemd/user/edgesync.service`.
#[must_use]
pub fn systemd_unit_path() -> Option<PathBuf> {
    Some(
        xdg_config_home()?
            .join("systemd")
            .join("user")
            .join(SYSTEMD_UNIT_NAME),
    )
}

/// Returns `~/.config/autostart/edgesync.desktop`.
#[must_use]
pub fn xdg_autostart_path() -> Option<PathBuf> {
    Some(
        xdg_config_home()?
            .join("autostart")
            .join(XDG_AUTOSTART_NAME),
    )
}

/// Renders the `systemd --user` service unit file for launching EdgeSync in the system tray.
#[must_use]
pub fn render_systemd_unit(exe_path: &Path) -> String {
    let escaped = exe_path
        .to_string_lossy()
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    format!(
        "[Unit]\n\
         Description=EdgeSync Garmin Edge Tray Sync\n\
         After=graphical-session.target\n\
         PartOf=graphical-session.target\n\
         \n\
         [Service]\n\
         Type=simple\n\
         ExecStart=\"{escaped}\" --tray\n\
         Restart=on-failure\n\
         RestartSec=5\n\
         \n\
         [Install]\n\
         WantedBy=graphical-session.target\n"
    )
}

/// Renders a standard XDG autostart `.desktop` entry for desktop environments that
/// do not activate `systemd --user` `graphical-session.target` (e.g. XFCE, MATE, i3).
#[must_use]
pub fn render_xdg_autostart_desktop(exe_path: &Path) -> String {
    let escaped = exe_path
        .to_string_lossy()
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=EdgeSync\n\
         Comment=Sync Garmin Edge FIT activities in the system tray\n\
         Exec=\"{escaped}\" --tray\n\
         Icon=edgesync\n\
         Terminal=false\n\
         Categories=Utility;Sports;\n\
         X-GNOME-Autostart-enabled=true\n"
    )
}

fn has_active_systemd_graphical_session() -> bool {
    Command::new("systemctl")
        .args(["--user", "is-active", "--quiet", "graphical-session.target"])
        .status()
        .is_ok_and(|s| s.success())
}

/// Checks whether tray autostart is currently enabled via `systemd --user` or XDG autostart.
#[must_use]
pub fn is_tray_autostart_enabled() -> bool {
    if xdg_autostart_path().is_some_and(|p| p.is_file()) {
        return true;
    }
    let Some(unit) = systemd_unit_path() else {
        return false;
    };
    if !unit.is_file() {
        return false;
    }
    let wants_link = unit.parent().map(|dir| {
        dir.join("graphical-session.target.wants")
            .join(SYSTEMD_UNIT_NAME)
    });
    wants_link.is_some_and(|p| p.exists() || p.symlink_metadata().is_ok())
}

/// Rejects temporary Cargo build paths so toggling autostart from a dev build
/// cannot point autostart config at `target/debug/edgesync`.
fn validate_autostart_exe(exe: &Path) -> Result<(), String> {
    let text = exe.to_string_lossy();
    if text.contains("/target/debug/") || text.contains("/target/release/") {
        return Err(
            "Tray autostart must be enabled from the installed EdgeSync binary, not a Cargo target build."
                .to_owned(),
        );
    }
    Ok(())
}

/// Installs/enables or disables/removes tray autostart (`systemd --user` when
/// `graphical-session.target` is active, otherwise `~/.config/autostart/edgesync.desktop`).
pub fn set_tray_autostart(enabled: bool) -> Result<String, String> {
    let unit_path = systemd_unit_path()
        .ok_or_else(|| "Could not determine ~/.config/systemd/user".to_owned())?;
    let unit_dir = unit_path
        .parent()
        .ok_or_else(|| "Invalid systemd user unit path".to_owned())?;
    let desktop_path =
        xdg_autostart_path().ok_or_else(|| "Could not determine ~/.config/autostart".to_owned())?;

    if enabled {
        let exe = std::env::current_exe()
            .map_err(|e| format!("Could not resolve EdgeSync executable path: {e}"))?;
        validate_autostart_exe(&exe)?;

        if has_active_systemd_graphical_session() {
            fs::create_dir_all(unit_dir)
                .map_err(|e| format!("Could not create {}: {e}", unit_dir.display()))?;
            fs::write(&unit_path, render_systemd_unit(&exe))
                .map_err(|e| format!("Could not write {}: {e}", unit_path.display()))?;

            let reload = Command::new("systemctl")
                .args(["--user", "daemon-reload"])
                .output();
            if let Err(e) = reload {
                return Err(format!(
                    "Wrote {}, but failed to run systemctl: {e}",
                    unit_path.display()
                ));
            }

            let out = Command::new("systemctl")
                .args(["--user", "enable", SYSTEMD_UNIT_NAME])
                .output()
                .map_err(|e| format!("Could not run systemctl enable: {e}"))?;
            if !out.status.success() {
                let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
                return Err(if stderr.is_empty() {
                    "systemctl --user enable edgesync.service failed".to_owned()
                } else {
                    stderr
                });
            }

            // Avoid duplicate launch if an XDG autostart entry existed previously.
            if desktop_path.exists() {
                let _ = fs::remove_file(&desktop_path);
            }

            Ok(format!(
                "Enabled tray autostart via {}",
                unit_path.display()
            ))
        } else {
            if let Some(autostart_dir) = desktop_path.parent() {
                fs::create_dir_all(autostart_dir)
                    .map_err(|e| format!("Could not create {}: {e}", autostart_dir.display()))?;
            }
            fs::write(&desktop_path, render_xdg_autostart_desktop(&exe))
                .map_err(|e| format!("Could not write {}: {e}", desktop_path.display()))?;

            Ok(format!(
                "Enabled tray autostart via {}",
                desktop_path.display()
            ))
        }
    } else {
        let _ = Command::new("systemctl")
            .args(["--user", "disable", SYSTEMD_UNIT_NAME])
            .output();
        let wants = unit_dir
            .join("graphical-session.target.wants")
            .join(SYSTEMD_UNIT_NAME);
        if wants.exists() || wants.symlink_metadata().is_ok() {
            let _ = fs::remove_file(&wants);
        }
        if unit_path.exists() {
            fs::remove_file(&unit_path)
                .map_err(|e| format!("Could not remove {}: {e}", unit_path.display()))?;
        }
        if desktop_path.exists() {
            fs::remove_file(&desktop_path)
                .map_err(|e| format!("Could not remove {}: {e}", desktop_path.display()))?;
        }
        let _ = Command::new("systemctl")
            .args(["--user", "daemon-reload"])
            .output();
        Ok("Disabled tray autostart.".to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn renders_title_templates_with_tokens_and_cleans_missing_distance() {
        let ts = Local
            .with_ymd_and_hms(2026, 6, 15, 7, 30, 0)
            .single()
            .expect("local ts")
            .with_timezone(&Utc);

        let full = render_title_template(
            "{time_of_day} {sport} ({distance})",
            Some(ts),
            Some(42_500.0),
            ActivityIcon::DistanceUnicycling,
            false,
        );
        assert_eq!(full, "Morning Distance Unicycling (42.5 km)");

        let no_dist = render_title_template(
            "{time_of_day} {sport} ({distance})",
            Some(ts),
            None,
            ActivityIcon::MountainUnicycling,
            false,
        );
        assert_eq!(no_dist, "Morning Mountain Unicycling");

        let by_day = render_title_template(
            "{day} {date} {sport}",
            Some(ts),
            None,
            ActivityIcon::GravelCycling,
            false,
        );
        assert_eq!(by_day, "Monday 2026-06-15 Gravel Cycling");
    }

    #[test]
    fn resolves_per_sport_defaults_over_global_defaults() {
        let mut settings = AppSettings {
            default_garmin_gear_id: Some("global-gear".into()),
            default_strava_gear_id: Some("global-bike".into()),
            default_title_template: "{time_of_day} {sport}".into(),
            ..Default::default()
        };
        settings.per_sport_defaults.insert(
            ActivityIcon::MountainUnicycling.code().to_owned(),
            SportDefaults {
                garmin_gear_id: Some("muni-275".into()),
                strava_gear_id: None,
                title_template: Some("Trail {sport}".into()),
                commute: false,
                trainer: false,
            },
        );

        let ts = Local
            .with_ymd_and_hms(2026, 6, 15, 18, 0, 0)
            .single()
            .expect("local ts")
            .with_timezone(&Utc);

        let muni =
            resolve_defaults_for_sport(&settings, ActivityIcon::MountainUnicycling, Some(ts), None);
        assert_eq!(muni.garmin_gear_id.as_deref(), Some("muni-275"));
        assert_eq!(muni.strava_gear_id.as_deref(), Some("global-bike"));
        assert_eq!(muni.title, "Trail Mountain Unicycling");

        let road = resolve_defaults_for_sport(&settings, ActivityIcon::RoadCycling, Some(ts), None);
        assert_eq!(road.garmin_gear_id.as_deref(), Some("global-gear"));
        assert_eq!(road.title, "Evening Road Cycling");
    }

    #[test]
    fn computes_deduplicated_month_and_ytd_summaries() {
        let now = Local
            .with_ymd_and_hms(2026, 6, 20, 12, 0, 0)
            .single()
            .expect("now");
        let june_ts = Local
            .with_ymd_and_hms(2026, 6, 10, 8, 0, 0)
            .single()
            .expect("june")
            .with_timezone(&Utc);
        let may_ts = Local
            .with_ymd_and_hms(2026, 5, 4, 8, 0, 0)
            .single()
            .expect("may")
            .with_timezone(&Utc);
        let last_year_ts = Local
            .with_ymd_and_hms(2025, 11, 1, 8, 0, 0)
            .single()
            .expect("2025")
            .with_timezone(&Utc);

        let device = vec![ActivityFile {
            path: PathBuf::from("a.fit"),
            filename: "a.fit".into(),
            size_bytes: 100,
            sha256: "sha-june".into(),
            started_at: Some(june_ts),
            duration_secs: Some(3600.0),
            elapsed_secs: Some(3700.0),
            distance_m: Some(30_000.0),
            avg_speed_mps: None,
            max_speed_mps: None,
            avg_hr_bpm: None,
            ascent_m: Some(400.0),
            sport: "Cycling".into(),
            parse_warning: None,
        }];

        let mut backups = BTreeMap::new();
        // Duplicate of device activity (must not double-count!)
        backups.insert(
            "sha-june".into(),
            BackupEntry {
                filename: "a.fit".into(),
                backup_path: "/archive/a.fit".into(),
                backed_up_at: june_ts,
                started_at: Some(june_ts),
                distance_m: Some(30_000.0),
                ascent_m: Some(400.0),
                duration_secs: Some(3600.0),
            },
        );
        // Earlier this year (YTD only)
        backups.insert(
            "sha-may".into(),
            BackupEntry {
                filename: "b.fit".into(),
                backup_path: "/archive/b.fit".into(),
                backed_up_at: may_ts,
                started_at: Some(may_ts),
                distance_m: Some(20_000.0),
                ascent_m: Some(250.0),
                duration_secs: Some(2400.0),
            },
        );
        // Previous year (excluded from both)
        backups.insert(
            "sha-2025".into(),
            BackupEntry {
                filename: "c.fit".into(),
                backup_path: "/archive/c.fit".into(),
                backed_up_at: last_year_ts,
                started_at: Some(last_year_ts),
                distance_m: Some(50_000.0),
                ascent_m: Some(900.0),
                duration_secs: Some(5000.0),
            },
        );

        let sums = compute_activity_summaries(&device, &backups, now);
        assert_eq!(sums.this_month.count, 1);
        assert!((sums.this_month.distance_m - 30_000.0).abs() < 0.1);
        assert_eq!(sums.ytd.count, 2);
        assert!((sums.ytd.distance_m - 50_000.0).abs() < 0.1);
        assert!((sums.ytd.ascent_m - 650.0).abs() < 0.1);
        assert!((sums.ytd.duration_secs - 6000.0).abs() < 0.1);
    }

    #[test]
    fn renders_valid_systemd_user_unit() {
        let unit = render_systemd_unit(Path::new("/usr/bin/edgesync"));
        assert!(unit.contains("ExecStart=\"/usr/bin/edgesync\" --tray"));
        assert!(unit.contains("WantedBy=graphical-session.target"));
    }

    #[test]
    fn renders_valid_xdg_autostart_desktop_entry() {
        let desktop = render_xdg_autostart_desktop(Path::new("/usr/bin/edgesync"));
        assert!(desktop.contains("[Desktop Entry]"));
        assert!(desktop.contains("Exec=\"/usr/bin/edgesync\" --tray"));
        assert!(desktop.contains("X-GNOME-Autostart-enabled=true"));
    }

    #[test]
    fn rejects_cargo_target_builds_for_tray_autostart() {
        assert!(validate_autostart_exe(Path::new("/usr/bin/edgesync")).is_ok());
        assert!(
            validate_autostart_exe(Path::new(
                "/home/crh/Projects/garmin/EdgeSync/target/debug/edgesync"
            ))
            .is_err()
        );
        assert!(
            validate_autostart_exe(Path::new(
                "/home/crh/Projects/garmin/EdgeSync/target/release/edgesync"
            ))
            .is_err()
        );
    }
}
