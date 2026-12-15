//! Garmin USB Mass Storage detection, `GarminDevice.xml` parsing, activity scanning,
//! and safe mount/eject via `udisksctl`.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

use chrono::{DateTime, Utc};
use serde::Deserialize;

use crate::fit::{self, ActivityFile};

/// Current connection state of a Garmin Edge device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeviceState {
    /// No Garmin mass-storage device found.
    Disconnected,
    /// A Garmin USB block device is plugged in, but not mounted yet.
    Unmounted {
        block_device: String,
        label: String,
        model: String,
    },
    /// A Garmin mass-storage device (or custom folder) is mounted and readable.
    Connected(MountedDevice),
}

/// Filesystem capacity metrics for a mounted Garmin mass-storage volume.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StorageInfo {
    pub total_bytes: u64,
    pub used_bytes: u64,
    pub avail_bytes: u64,
}

impl StorageInfo {
    /// Fraction of storage currently used in `0.0..=1.0`.
    #[must_use]
    pub fn used_fraction(&self) -> f32 {
        if self.total_bytes == 0 {
            0.0
        } else {
            (self.used_bytes as f64 / self.total_bytes as f64).clamp(0.0, 1.0) as f32
        }
    }

    /// Human-readable summary such as `"18.4 / 53.2 MB"`.
    #[must_use]
    pub fn summary(&self) -> String {
        format!(
            "{} / {}",
            format_bytes(self.used_bytes),
            format_bytes(self.total_bytes)
        )
    }
}

/// Battery charge status for a connected Garmin device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BatteryStatus {
    /// Exact battery percentage reported by OS power supply / HID.
    Level { percent: u8, charging: bool },
    /// Connected over USB Mass Storage (actively drawing 5V USB charge, exact % not exposed by hardware).
    UsbCharging,
    /// Battery telemetry unavailable (e.g. custom folder mode).
    Unavailable,
}

/// Where a course / route file resides on a connected Garmin Edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum CourseLocation {
    /// Staged in `Garmin/NewFiles/` to be automatically imported on next device boot.
    QueuedNewFiles,
    /// Already imported and stored in `Garmin/Courses/`.
    InstalledCourse,
}

/// A course or route file found on the connected Garmin Edge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CourseFile {
    pub filename: String,
    pub extension: String,
    pub path: PathBuf,
    pub size_bytes: u64,
    pub modified: Option<DateTime<Utc>>,
    pub location: CourseLocation,
}

/// Summary returned after copying route/course files into `Garmin/NewFiles/`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CourseSendReport {
    pub copied: Vec<String>,
    pub skipped: Vec<(String, String)>,
}

/// Information about a mounted Garmin device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MountedDevice {
    pub mount_point: PathBuf,
    pub garmin_dir: PathBuf,
    pub activities_dir: PathBuf,
    pub new_files_dir: PathBuf,
    pub courses_dir: PathBuf,
    pub block_device: Option<String>,
    pub name: String,
    pub software_version: Option<String>,
    pub unit_id: Option<String>,
    pub storage: Option<StorageInfo>,
    pub battery: BatteryStatus,
    pub is_custom_dir: bool,
}

impl MountedDevice {
    /// Human-friendly title like `"Garmin Edge 500 (v3.30)"`.
    #[must_use]
    pub fn display_title(&self) -> String {
        match &self.software_version {
            Some(ver) => format!("{} (v{ver})", self.name),
            None => self.name.clone(),
        }
    }
}

/// Cache key for parsed `.fit` files so repeated polls do not re-parse unchanged rides.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FileCacheKey {
    pub path: PathBuf,
    pub size: u64,
    pub modified: Option<SystemTime>,
}

/// Scans for a custom device folder, a mounted Garmin Edge volume, or an unmounted
/// Garmin USB block device.
#[must_use]
pub fn detect_device(custom_dir: Option<&Path>) -> DeviceState {
    if let Some(dir) = custom_dir
        && dir.is_dir()
        && let Some(mounted) = inspect_mount_point(dir, None, true)
    {
        return DeviceState::Connected(mounted);
    }

    if let Ok(mounts) = fs::read_to_string("/proc/mounts") {
        for (block_dev, mount_path) in parse_proc_mounts(&mounts) {
            if let Some(mounted) = inspect_mount_point(&mount_path, Some(block_dev), false) {
                return DeviceState::Connected(mounted);
            }
        }
    }

    if let Some(unmounted) = detect_unmounted_garmin_block() {
        return unmounted;
    }

    DeviceState::Disconnected
}

/// Checks whether `root` looks like a Garmin mass-storage volume (or custom activities directory).
pub fn inspect_mount_point(
    root: &Path,
    block_device: Option<String>,
    is_custom_dir: bool,
) -> Option<MountedDevice> {
    let garmin_dir = find_child_ci(root, "garmin");
    let activities_dir = garmin_dir
        .as_deref()
        .and_then(|g| find_child_ci(g, "activities").or_else(|| find_child_ci(g, "activity")))
        .or_else(|| {
            if is_custom_dir {
                find_child_ci(root, "activities")
                    .or_else(|| find_child_ci(root, "activity"))
                    .or_else(|| Some(root.to_path_buf()))
            } else {
                None
            }
        })?;

    let device_xml = garmin_dir
        .as_deref()
        .and_then(|g| find_child_ci(g, "garmindevice.xml"));

    // For non-custom mounts, require either GarminDevice.xml or a Garmin/Activities folder.
    if !is_custom_dir && garmin_dir.is_none() {
        return None;
    }

    let (name, software_version, unit_id) = device_xml
        .as_deref()
        .and_then(|p| fs::read_to_string(p).ok())
        .map(|xml| parse_garmin_device_xml(&xml))
        .unwrap_or_else(|| {
            let label = root
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Garmin Device".to_owned());
            let name = if is_custom_dir {
                format!("Custom Folder ({label})")
            } else {
                format!("Garmin ({label})")
            };
            (name, None, None)
        });

    let storage = query_storage(root);
    let battery = if is_custom_dir {
        BatteryStatus::Unavailable
    } else {
        query_garmin_battery().unwrap_or(BatteryStatus::UsbCharging)
    };

    let resolved_garmin_dir = garmin_dir.unwrap_or_else(|| root.to_path_buf());
    let new_files_dir = find_child_ci(&resolved_garmin_dir, "newfiles")
        .unwrap_or_else(|| resolved_garmin_dir.join("NewFiles"));
    let courses_dir = find_child_ci(&resolved_garmin_dir, "courses")
        .unwrap_or_else(|| resolved_garmin_dir.join("Courses"));

    Some(MountedDevice {
        mount_point: root.to_path_buf(),
        garmin_dir: resolved_garmin_dir,
        activities_dir,
        new_files_dir,
        courses_dir,
        block_device,
        name,
        software_version,
        unit_id,
        storage,
        battery,
        is_custom_dir,
    })
}

/// Scans `activities_dir` for `.fit` files, reusing cached metadata when unchanged
/// and pruning stale cache entries that are no longer present in `activities_dir`.
pub fn scan_activities(
    activities_dir: &Path,
    cache: &mut HashMap<FileCacheKey, ActivityFile>,
) -> Vec<ActivityFile> {
    let Ok(entries) = fs::read_dir(activities_dir) else {
        cache.clear();
        cache.shrink_to_fit();
        return Vec::new();
    };

    let mut rides = Vec::new();
    let mut seen_keys = HashSet::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let is_fit = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("fit"));
        if !is_fit {
            continue;
        }

        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let key = FileCacheKey {
            path: path.clone(),
            size: meta.len(),
            modified: meta.modified().ok(),
        };

        if let Some(cached) = cache.get(&key) {
            rides.push(cached.clone());
            seen_keys.insert(key);
            continue;
        }

        if let Ok(parsed) = fit::parse_fit_file(&path) {
            cache.insert(key.clone(), parsed.clone());
            seen_keys.insert(key);
            rides.push(parsed);
        }
    }

    cache.retain(|k, _| seen_keys.contains(k));
    if cache.capacity() > cache.len().saturating_mul(2).max(64) {
        cache.shrink_to_fit();
    }

    // Newest activities first, tie-breaking by filename descending.
    rides.sort_by(|a, b| {
        b.started_at
            .cmp(&a.started_at)
            .then_with(|| b.filename.cmp(&a.filename))
    });
    rides
}

/// Returns `true` if `path` has a course/route extension accepted by Garmin Edge `NewFiles/`.
#[must_use]
pub fn is_supported_course_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            ext.eq_ignore_ascii_case("gpx")
                || ext.eq_ignore_ascii_case("tcx")
                || ext.eq_ignore_ascii_case("fit")
                || ext.eq_ignore_ascii_case("crs")
        })
}

/// Scans `Garmin/NewFiles/` (queued for next boot) and `Garmin/Courses/` (already installed).
#[must_use]
pub fn scan_courses(device: &MountedDevice) -> Vec<CourseFile> {
    let mut results = Vec::new();
    collect_course_dir(
        &device.new_files_dir,
        CourseLocation::QueuedNewFiles,
        &mut results,
    );
    collect_course_dir(
        &device.courses_dir,
        CourseLocation::InstalledCourse,
        &mut results,
    );

    results.sort_by(|a, b| {
        a.location
            .cmp(&b.location)
            .then_with(|| b.modified.cmp(&a.modified))
            .then_with(|| {
                a.filename
                    .to_ascii_lowercase()
                    .cmp(&b.filename.to_ascii_lowercase())
            })
    });
    results
}

fn collect_course_dir(dir: &Path, location: CourseLocation, out: &mut Vec<CourseFile>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() || !is_supported_course_path(&path) {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let filename = entry.file_name().to_string_lossy().into_owned();
        let extension = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_uppercase)
            .unwrap_or_default();
        let modified = meta.modified().ok().map(DateTime::<Utc>::from);
        out.push(CourseFile {
            filename,
            extension,
            path,
            size_bytes: meta.len(),
            modified,
            location,
        });
    }
}

/// Copies one or more `.gpx` / `.tcx` / `.fit` / `.crs` files into `Garmin/NewFiles/`
/// so the Garmin Edge imports them as courses on next boot.
pub fn send_course_files(
    device: &MountedDevice,
    sources: &[PathBuf],
) -> Result<CourseSendReport, String> {
    fs::create_dir_all(&device.new_files_dir).map_err(|e| {
        format!(
            "Failed to create {} on device: {e}",
            device.new_files_dir.display()
        )
    })?;

    let mut report = CourseSendReport::default();

    for src in sources {
        let display_name = src
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| src.display().to_string());

        if !src.is_file() {
            report
                .skipped
                .push((display_name, "Not a readable file".to_owned()));
            continue;
        }
        if !is_supported_course_path(src) {
            report.skipped.push((
                display_name,
                "Unsupported file type (expected .gpx, .tcx, .fit, or .crs)".to_owned(),
            ));
            continue;
        }

        let safe_name = sanitize_fat32_filename(&display_name);
        let dest = device.new_files_dir.join(&safe_name);

        // Guard against self-copy (fs::copy(p, p) truncates on Linux).
        if same_path_or_canonical(src, &dest) {
            report.skipped.push((
                display_name,
                "Already queued in Garmin/NewFiles/".to_owned(),
            ));
            continue;
        }

        match fs::copy(src, &dest) {
            Ok(_) => {
                // Flush the FAT32 destination file to reduce risk on USB unplug.
                if let Ok(file) = File::open(&dest) {
                    let _ = file.sync_all();
                }
                report.copied.push(safe_name);
            }
            Err(err) => {
                report
                    .skipped
                    .push((display_name, format!("Copy failed: {err}")));
            }
        }
    }

    Ok(report)
}

/// Deletes a single course file located strictly inside `Garmin/NewFiles/` or `Garmin/Courses/`.
pub fn delete_course_file(device: &MountedDevice, path: &Path) -> Result<String, String> {
    let canonical =
        fs::canonicalize(path).map_err(|e| format!("Could not resolve {}: {e}", path.display()))?;

    let in_new_files = fs::canonicalize(&device.new_files_dir)
        .map(|d| canonical.starts_with(&d))
        .unwrap_or(false);
    let in_courses = fs::canonicalize(&device.courses_dir)
        .map(|d| canonical.starts_with(&d))
        .unwrap_or(false);

    if !in_new_files && !in_courses {
        return Err("Refused to delete file outside Garmin/NewFiles or Garmin/Courses.".to_owned());
    }

    let filename = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());

    fs::remove_file(&canonical).map_err(|e| format!("Failed to remove {filename}: {e}"))?;
    Ok(filename)
}

/// Opens a native Linux file picker (`zenity` or `kdialog`) to choose course files.
/// Returns `Ok(Vec::new())` if the user cancels the dialog.
pub fn pick_course_files_dialog() -> Result<Vec<PathBuf>, String> {
    if let Ok(output) = Command::new("zenity")
        .args([
            "--file-selection",
            "--multiple",
            "--separator=\n",
            "--title=Send Course Files to Garmin Edge",
            "--file-filter=Garmin Courses (*.gpx *.tcx *.fit *.crs) | *.gpx *.GPX *.tcx *.TCX *.fit *.FIT *.crs *.CRS",
            "--file-filter=All Files | *",
        ])
        .output()
    {
        if output.status.success() {
            let paths = String::from_utf8_lossy(&output.stdout)
                .lines()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
                .collect();
            return Ok(paths);
        }
        // Exit code 1 = user clicked Cancel in zenity.
        if output.status.code() == Some(1) {
            return Ok(Vec::new());
        }
    }

    if let Ok(output) = Command::new("kdialog")
        .args([
            "--getopenfilename",
            "--multiple",
            "--separate-output",
            "--title",
            "Send Course Files to Garmin Edge",
            "",
            "Garmin Courses (*.gpx *.tcx *.fit *.crs)|All Files (*)",
        ])
        .output()
    {
        if output.status.success() {
            let paths = String::from_utf8_lossy(&output.stdout)
                .lines()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
                .collect();
            return Ok(paths);
        }
        if output.status.code() == Some(1) {
            return Ok(Vec::new());
        }
    }

    Err(
        "No native file picker (zenity or kdialog) found. Drag and drop .gpx/.tcx/.fit files directly onto the EdgeSync window instead."
            .to_owned(),
    )
}

/// Opens a native Linux save dialog (`zenity` / `kdialog`) to choose a destination `.gpx` file.
/// Returns `Ok(None)` when the user cancels the dialog.
pub fn save_gpx_file_dialog(suggested_name: &str) -> Result<Option<PathBuf>, String> {
    let default_dir = std::env::var_os("HOME")
        .map(PathBuf::from)
        .map(|h| {
            let docs = h.join("Documents");
            if docs.is_dir() { docs } else { h }
        })
        .unwrap_or_else(|| PathBuf::from("."));
    let safe_name = sanitize_gpx_filename(suggested_name);
    let suggested_path = default_dir.join(&safe_name);

    if let Ok(output) = Command::new("zenity")
        .args([
            "--file-selection",
            "--save",
            "--confirm-overwrite",
            "--title=Export Activity as GPX",
            "--file-filter=GPX Track (*.gpx) | *.gpx *.GPX",
            "--file-filter=All Files | *",
            &format!("--filename={}", suggested_path.display()),
        ])
        .output()
    {
        if output.status.success() {
            let picked = String::from_utf8_lossy(&output.stdout).trim().to_owned();
            if picked.is_empty() {
                return Ok(None);
            }
            return Ok(Some(ensure_gpx_extension(PathBuf::from(picked))));
        }
        if output.status.code() == Some(1) {
            return Ok(None);
        }
    }

    if let Ok(output) = Command::new("kdialog")
        .args([
            "--getsavefilename",
            &suggested_path.to_string_lossy(),
            "GPX Track (*.gpx)|All Files (*)",
            "--title",
            "Export Activity as GPX",
        ])
        .output()
    {
        if output.status.success() {
            let picked = String::from_utf8_lossy(&output.stdout).trim().to_owned();
            if picked.is_empty() {
                return Ok(None);
            }
            return Ok(Some(ensure_gpx_extension(PathBuf::from(picked))));
        }
        if output.status.code() == Some(1) {
            return Ok(None);
        }
    }

    Err(
        "No native save dialog (zenity or kdialog) found. Install zenity or kdialog to export GPX files."
            .to_owned(),
    )
}

fn sanitize_gpx_filename(raw: &str) -> String {
    let stem = Path::new(raw)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("activity")
        .trim();
    let cleaned: String = stem
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\0' => '_',
            other => other,
        })
        .collect();
    let cleaned = cleaned.trim().trim_matches('.');
    let base = if cleaned.is_empty() {
        "activity"
    } else {
        cleaned
    };
    format!("{base}.gpx")
}

fn ensure_gpx_extension(mut path: PathBuf) -> PathBuf {
    let has_gpx = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("gpx"));
    if !has_gpx {
        path.set_extension("gpx");
    }
    path
}

fn same_path_or_canonical(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => false,
    }
}

/// Sanitizes a filename so it is safe on Garmin FAT32 filesystems.
#[must_use]
pub fn sanitize_fat32_filename(raw: &str) -> String {
    let base = Path::new(raw)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("course.gpx");
    let cleaned: String = base
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' | '\0' => '_',
            c if c.is_control() => '_',
            _ => c,
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty() {
        "course.gpx".to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// Mounts an unmounted USB block device via `udisksctl`.
pub fn mount_device(block_device: &str) -> Result<String, String> {
    let output = Command::new("udisksctl")
        .args(["mount", "-b", block_device])
        .output()
        .map_err(|e| format!("Failed to run udisksctl: {e}"))?;

    if output.status.success() {
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        Ok(if stdout.is_empty() {
            format!("Mounted {block_device}")
        } else {
            stdout
        })
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        Err(if stderr.is_empty() {
            format!("udisksctl mount exited with {}", output.status)
        } else {
            stderr
        })
    }
}

/// Flushes buffers, unmounts, and powers off a mounted Garmin USB block device.
pub fn eject_device(device: &MountedDevice) -> Result<String, String> {
    let Some(block_dev) = device.block_device.as_deref() else {
        return Err("Custom folder cannot be ejected.".to_owned());
    };

    // Best-effort filesystem sync before unmount.
    let _ = Command::new("sync").status();

    let unmount = Command::new("udisksctl")
        .args(["unmount", "-b", block_dev])
        .output()
        .map_err(|e| format!("Failed to run udisksctl: {e}"))?;

    if !unmount.status.success() {
        let stderr = String::from_utf8_lossy(&unmount.stderr).trim().to_owned();
        return Err(if stderr.is_empty() {
            format!("Failed to unmount {block_dev}")
        } else {
            stderr
        });
    }

    // Attempt power-off on the parent disk if block_dev is a partition (e.g. /dev/sdb1 -> /dev/sdb)
    // or directly on block_dev (Edge 500 often formats the whole raw disk as FAT without partitions).
    let power_off = Command::new("udisksctl")
        .args(["power-off", "-b", block_dev])
        .output();

    match power_off {
        Ok(out) if out.status.success() => Ok(format!(
            "{} safely ejected. You may unplug USB.",
            device.name
        )),
        _ => Ok(format!(
            "{} unmounted safely. You may unplug USB.",
            device.name
        )),
    }
}

fn find_child_ci(dir: &Path, target_lower: &str) -> Option<PathBuf> {
    let entries = fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        if entry
            .file_name()
            .to_str()
            .is_some_and(|n| n.eq_ignore_ascii_case(target_lower))
        {
            return Some(entry.path());
        }
    }
    None
}

/// Extracts candidate `(block_device, mount_point)` pairs from `/proc/mounts`.
pub fn parse_proc_mounts(contents: &str) -> Vec<(String, PathBuf)> {
    let mut results = Vec::new();
    for line in contents.lines() {
        let mut parts = line.split_whitespace();
        let Some(dev) = parts.next() else {
            continue;
        };
        let Some(raw_mount) = parts.next() else {
            continue;
        };
        let Some(fs_type) = parts.next() else {
            continue;
        };

        // Only consider real block devices (Edge 500 uses vfat/msdos/fat).
        if !dev.starts_with("/dev/") {
            continue;
        }
        if matches!(
            fs_type,
            "squashfs" | "tmpfs" | "devtmpfs" | "proc" | "sysfs" | "overlay" | "efivarfs"
        ) {
            continue;
        }

        let mount = unescape_mount_path(raw_mount);
        // Skip system roots to avoid wasting syscalls on /, /boot, /home.
        if mount == "/" || mount == "/boot" || mount == "/home" || mount.starts_with("/var/") {
            continue;
        }

        results.push((dev.to_owned(), PathBuf::from(mount)));
    }
    results
}

fn unescape_mount_path(raw: &str) -> String {
    raw.replace("\\040", " ")
        .replace("\\011", "\t")
        .replace("\\012", "\n")
        .replace("\\134", "\\")
}

/// Parses `<Description>`, `<SoftwareVersion>`, and `<SerialNumber>`/`<Id>` from `GarminDevice.xml`.
#[must_use]
pub fn parse_garmin_device_xml(xml: &str) -> (String, Option<String>, Option<String>) {
    let desc = extract_xml_tag(xml, "Description")
        .map(|s| {
            if s.to_ascii_lowercase().contains("garmin") {
                s
            } else {
                format!("Garmin {s}")
            }
        })
        .unwrap_or_else(|| "Garmin Device".to_owned());

    let sw = extract_xml_tag(xml, "SoftwareVersion").map(|raw| format_garmin_sw_version(&raw));
    let id = extract_xml_tag(xml, "SerialNumber").or_else(|| extract_xml_tag(xml, "Id"));
    (desc, sw, id)
}

/// Attempts to read an exact Garmin device battery level from `/sys/class/power_supply/`.
///
/// Legacy USB Mass Storage units like the Edge 500 do not expose a kernel power supply entry,
/// in which case this returns `None` and callers fall back to `BatteryStatus::UsbCharging`.
#[must_use]
pub fn query_garmin_battery() -> Option<BatteryStatus> {
    query_garmin_battery_in(Path::new("/sys/class/power_supply"))
}

fn query_garmin_battery_in(power_supply_root: &Path) -> Option<BatteryStatus> {
    let entries = fs::read_dir(power_supply_root).ok()?;
    for entry in entries.flatten() {
        let dir = entry.path();
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        let manufacturer = fs::read_to_string(dir.join("manufacturer"))
            .unwrap_or_default()
            .to_ascii_lowercase();
        let model_name = fs::read_to_string(dir.join("model_name"))
            .unwrap_or_default()
            .to_ascii_lowercase();

        let is_garmin = name.contains("garmin")
            || manufacturer.contains("garmin")
            || model_name.contains("garmin")
            || model_name.contains("edge");
        if !is_garmin {
            continue;
        }

        let cap_str = fs::read_to_string(dir.join("capacity")).ok()?;
        let percent = cap_str.trim().parse::<u8>().ok()?.min(100);
        let status_str = fs::read_to_string(dir.join("status"))
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        let charging = status_str == "charging" || status_str == "full";
        return Some(BatteryStatus::Level { percent, charging });
    }
    None
}

/// Queries filesystem storage capacity for `path` via `df -B1 --output=size,used,avail`.
#[must_use]
pub fn query_storage(path: &Path) -> Option<StorageInfo> {
    let output = Command::new("df")
        .args(["-B1", "--output=size,used,avail"])
        .arg(path)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_df_output(&stdout)
}

fn parse_df_output(stdout: &str) -> Option<StorageInfo> {
    let line = stdout.lines().nth(1)?;
    let mut nums = line
        .split_whitespace()
        .filter_map(|part| part.parse::<u64>().ok());
    let total_bytes = nums.next()?;
    let used_bytes = nums.next()?;
    let avail_bytes = nums.next()?;
    if total_bytes == 0 {
        return None;
    }
    Some(StorageInfo {
        total_bytes,
        used_bytes,
        avail_bytes,
    })
}

/// Formats a byte count cleanly in KB, MB, or GB.
#[must_use]
pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.1} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

fn extract_xml_tag(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)? + start;
    let value = xml[start..end].trim();
    if value.is_empty() {
        None
    } else {
        Some(value.to_owned())
    }
}

fn format_garmin_sw_version(raw: &str) -> String {
    if raw.contains('.') {
        return raw.to_owned();
    }
    if let Ok(num) = raw.parse::<u32>()
        && num >= 100
    {
        return format!("{}.{:02}", num / 100, num % 100);
    }
    raw.to_owned()
}

#[derive(Deserialize)]
struct LsblkOutput {
    #[serde(default)]
    blockdevices: Vec<LsblkDevice>,
}

#[derive(Deserialize)]
struct LsblkDevice {
    name: String,
    label: Option<String>,
    mountpoint: Option<String>,
    model: Option<String>,
    vendor: Option<String>,
    #[serde(default)]
    children: Vec<LsblkDevice>,
}

/// Garmin International's official USB Vendor ID (`0x091e`).
const GARMIN_USB_VENDOR_ID: &str = "091e";

/// Fast pure-sysfs pre-check that returns `true` if a Garmin USB device (`091e`) is
/// attached, avoiding spawning `lsblk` on every 4-second tray poll while idle.
/// Fails open (`true`) if `/sys/bus/usb/devices` cannot be read.
fn has_garmin_usb_device() -> bool {
    has_garmin_usb_device_in(Path::new("/sys/bus/usb/devices"))
}

fn has_garmin_usb_device_in(usb_devices_root: &Path) -> bool {
    let Ok(entries) = fs::read_dir(usb_devices_root) else {
        return true;
    };
    for entry in entries.flatten() {
        if let Ok(vendor) = fs::read_to_string(entry.path().join("idVendor"))
            && vendor.trim().eq_ignore_ascii_case(GARMIN_USB_VENDOR_ID)
        {
            return true;
        }
    }
    false
}

fn detect_unmounted_garmin_block() -> Option<DeviceState> {
    if !has_garmin_usb_device() {
        return None;
    }
    let output = Command::new("lsblk")
        .args(["-J", "-o", "NAME,LABEL,MOUNTPOINT,MODEL,VENDOR"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let parsed: LsblkOutput = serde_json::from_slice(&output.stdout).ok()?;
    find_unmounted_in_tree(&parsed.blockdevices, "", "")
}

fn find_unmounted_in_tree(
    devices: &[LsblkDevice],
    parent_vendor: &str,
    parent_model: &str,
) -> Option<DeviceState> {
    for dev in devices {
        let vendor = dev
            .vendor
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(parent_vendor);
        let model = dev
            .model
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(parent_model);
        let label = dev.label.as_deref().map(str::trim).unwrap_or("");

        if !dev.children.is_empty() {
            if let Some(found) = find_unmounted_in_tree(&dev.children, vendor, model) {
                return Some(found);
            }
            continue;
        }

        let is_garmin = vendor.to_ascii_lowercase().contains("garmin")
            || model.to_ascii_lowercase().contains("garmin")
            || model.to_ascii_lowercase().contains("edge")
            || label.eq_ignore_ascii_case("garmin")
            || label.to_ascii_lowercase().contains("edge");

        if is_garmin && dev.mountpoint.as_deref().unwrap_or("").is_empty() {
            return Some(DeviceState::Unmounted {
                block_device: format!("/dev/{}", dev.name),
                label: if label.is_empty() {
                    "GARMIN".to_owned()
                } else {
                    label.to_owned()
                },
                model: if model.is_empty() {
                    "Garmin Edge".to_owned()
                } else {
                    model.to_owned()
                },
            });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_garmin_device_xml_edge_500() {
        let xml = r#"
        <Device>
          <Model>
            <PartNumber>006-B1036-00</PartNumber>
            <SoftwareVersion>330</SoftwareVersion>
            <Description>Edge 500</Description>
          </Model>
          <Id>3812345678</Id>
        </Device>
        "#;
        let (name, sw, id) = parse_garmin_device_xml(xml);
        assert_eq!(name, "Garmin Edge 500");
        assert_eq!(sw.as_deref(), Some("3.30"));
        assert_eq!(id.as_deref(), Some("3812345678"));
    }

    #[test]
    fn parses_proc_mounts_and_unescapes_spaces() {
        let mounts = "\
/dev/nvme0n1p2 / btrfs rw 0 0
/dev/sda /run/media/crh/GARMIN\\040EDGE vfat rw,nosuid,nodev 0 0
tmpfs /run tmpfs rw 0 0
";
        let found = parse_proc_mounts(mounts);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].0, "/dev/sda");
        assert_eq!(found[0].1, PathBuf::from("/run/media/crh/GARMIN EDGE"));
    }

    #[test]
    fn reads_garmin_battery_from_sysfs_when_present() {
        let dir = tempfile::tempdir().expect("tempdir");
        let ps = dir.path().join("hid-garmin-battery");
        fs::create_dir_all(&ps).expect("mkdir");
        fs::write(ps.join("manufacturer"), "Garmin\n").expect("write");
        fs::write(ps.join("capacity"), "78\n").expect("write");
        fs::write(ps.join("status"), "Charging\n").expect("write");

        let bat = query_garmin_battery_in(dir.path());
        assert_eq!(
            bat,
            Some(BatteryStatus::Level {
                percent: 78,
                charging: true
            })
        );
    }

    #[test]
    fn parses_df_storage_output_and_formats_bytes() {
        let out = "   1B-blocks     Used    Avail\n    56623104 19293798 37329306\n";
        let info = parse_df_output(out).expect("parse df");
        assert_eq!(info.total_bytes, 56_623_104);
        assert_eq!(info.used_bytes, 19_293_798);
        assert!((info.used_fraction() - 0.3407).abs() < 0.01);
        assert_eq!(format_bytes(56_623_104), "54.0 MB");
        assert_eq!(format_bytes(2_147_483_648), "2.0 GB");
    }

    #[test]
    fn detects_mounted_edge_500_tree() {
        let dir = tempfile::tempdir().expect("tempdir");
        let garmin = dir.path().join("Garmin");
        let activities = garmin.join("Activities");
        fs::create_dir_all(&activities).expect("mkdir");
        fs::write(
            garmin.join("GarminDevice.xml"),
            "<Device><Model><Description>Edge 500</Description><SoftwareVersion>330</SoftwareVersion></Model></Device>",
        )
        .expect("write xml");

        let found =
            inspect_mount_point(dir.path(), Some("/dev/sdb".into()), false).expect("should detect");
        assert_eq!(found.display_title(), "Garmin Edge 500 (v3.30)");
        assert_eq!(found.activities_dir, activities);
        assert_eq!(found.new_files_dir, garmin.join("NewFiles"));
        assert_eq!(found.courses_dir, garmin.join("Courses"));
    }

    #[test]
    fn sends_scans_and_safely_deletes_course_files() {
        let dev_dir = tempfile::tempdir().expect("dev tempdir");
        let src_dir = tempfile::tempdir().expect("src tempdir");
        let garmin = dev_dir.path().join("Garmin");
        fs::create_dir_all(garmin.join("Activities")).expect("mkdir activities");
        fs::create_dir_all(garmin.join("Courses")).expect("mkdir courses");
        fs::write(garmin.join("Courses").join("existing.fit"), b"COURSE-FIT").expect("write");

        let mounted = inspect_mount_point(dev_dir.path(), Some("/dev/sdb".into()), false)
            .expect("detect device");

        let gpx = src_dir.path().join("Sunday: Loop?.gpx");
        let txt = src_dir.path().join("notes.txt");
        fs::write(&gpx, b"<gpx/>").expect("write gpx");
        fs::write(&txt, b"hello").expect("write txt");

        let report = send_course_files(&mounted, &[gpx, txt]).expect("send courses");
        assert_eq!(report.copied, vec!["Sunday_ Loop_.gpx".to_owned()]);
        assert_eq!(report.skipped.len(), 1);
        assert_eq!(report.skipped[0].0, "notes.txt");

        // Re-sending the already-queued file onto itself must skip instead of truncating.
        let queued_path = mounted.new_files_dir.join("Sunday_ Loop_.gpx");
        let self_report =
            send_course_files(&mounted, std::slice::from_ref(&queued_path)).expect("self send");
        assert!(self_report.copied.is_empty());
        assert_eq!(self_report.skipped.len(), 1);
        assert_eq!(fs::read(&queued_path).expect("read queued"), b"<gpx/>");

        let courses = scan_courses(&mounted);
        assert_eq!(courses.len(), 2);
        assert_eq!(courses[0].location, CourseLocation::QueuedNewFiles);
        assert_eq!(courses[0].filename, "Sunday_ Loop_.gpx");
        assert_eq!(courses[1].location, CourseLocation::InstalledCourse);
        assert_eq!(courses[1].filename, "existing.fit");

        // Deleting a queued course succeeds.
        let removed = delete_course_file(&mounted, &courses[0].path).expect("delete course");
        assert_eq!(removed, "Sunday_ Loop_.gpx");
        assert_eq!(scan_courses(&mounted).len(), 1);

        // Deleting a file outside NewFiles / Courses is refused.
        let outside = garmin.join("Activities").join("ride.fit");
        fs::write(&outside, b"FIT").expect("write outside");
        assert!(delete_course_file(&mounted, &outside).is_err());
        assert!(outside.exists());
    }

    #[test]
    fn scan_activities_prunes_stale_cache_entries() {
        let dir = tempfile::tempdir().expect("tempdir");
        let a = dir.path().join("2026-06-01-08-00-00.fit");
        let b = dir.path().join("2026-06-02-08-00-00.fit");
        fs::write(&a, b"not-a-real-fit-a").expect("write a");
        fs::write(&b, b"not-a-real-fit-b").expect("write b");

        let mut cache = HashMap::new();
        let first = scan_activities(dir.path(), &mut cache);
        assert_eq!(first.len(), 2);
        assert_eq!(cache.len(), 2);

        fs::remove_file(&a).expect("remove a");
        let second = scan_activities(dir.path(), &mut cache);
        assert_eq!(second.len(), 1);
        assert_eq!(cache.len(), 1);
    }

    #[test]
    fn detects_garmin_usb_vendor_id_in_sysfs() {
        let dir = tempfile::tempdir().expect("tempdir");
        let other = dir.path().join("1-1");
        fs::create_dir_all(&other).expect("mkdir");
        fs::write(other.join("idVendor"), "1d6b\n").expect("write");
        assert!(!has_garmin_usb_device_in(dir.path()));

        let garmin = dir.path().join("1-2");
        fs::create_dir_all(&garmin).expect("mkdir");
        fs::write(garmin.join("idVendor"), "091e\n").expect("write");
        assert!(has_garmin_usb_device_in(dir.path()));
    }
}
