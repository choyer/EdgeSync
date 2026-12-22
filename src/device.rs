//! Garmin USB Mass Storage & MTP detection, `GarminDevice.xml` parsing, activity scanning,
//! and safe mount/eject via `udisksctl` (USB Mass Storage) and `gio` / `gvfs-mtp` (MTP).

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

use chrono::{DateTime, Utc};
use serde::Deserialize;

use crate::fit::{self, ActivityFile};

/// Mount target for a detected but not-yet-mounted Garmin USB device.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum MountTarget {
    /// Traditional USB Mass Storage block device (e.g. `/dev/sda`), mounted via `udisksctl`.
    BlockDevice(String),
    /// Media Transfer Protocol URI (e.g. `mtp://Garmin_Edge_1040_.../` or `mtp://[usb:001,012]/`),
    /// mounted via `gio mount`.
    MtpUri(String),
}

impl MountTarget {
    /// Underlying block device path or MTP URI string.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::BlockDevice(dev) => dev.as_str(),
            Self::MtpUri(uri) => uri.as_str(),
        }
    }

    /// Returns `true` when this target uses Media Transfer Protocol (`gio mount`).
    #[must_use]
    pub fn is_mtp(&self) -> bool {
        matches!(self, Self::MtpUri(_))
    }

    /// Short protocol label for compact UI badges and spec rows.
    #[must_use]
    pub fn kind_label(&self) -> &'static str {
        match self {
            Self::BlockDevice(_) => "USB",
            Self::MtpUri(_) => "MTP",
        }
    }

    /// Name of the system helper used to mount this target.
    #[must_use]
    pub fn helper_name(&self) -> &'static str {
        match self {
            Self::BlockDevice(_) => "udisks2",
            Self::MtpUri(_) => "gio / gvfs-mtp",
        }
    }
}

/// Transport backing a mounted Garmin device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeviceTransport {
    /// Mounted USB Mass Storage block device (e.g. Edge 500/520/530/830/1030).
    UsbMassStorage { block_device: String },
    /// Mounted Media Transfer Protocol session exposed via GVFS FUSE
    /// (e.g. Edge 540/840/1040/1050).
    Mtp {
        /// GVFS mount root directory passed to `gio mount -u`.
        gvfs_mount_root: PathBuf,
        /// Optional `mtp://...` activation URI.
        uri: Option<String>,
    },
    /// User-selected custom local directory.
    CustomFolder,
}

/// Current connection state of a Garmin Edge device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeviceState {
    /// No Garmin mass-storage or MTP device found.
    Disconnected,
    /// A Garmin USB device is plugged in, but not mounted yet.
    Unmounted {
        target: MountTarget,
        label: String,
        model: String,
    },
    /// A Garmin mass-storage device, MTP device, or custom folder is mounted and readable.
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
    pub transport: DeviceTransport,
    pub name: String,
    pub software_version: Option<String>,
    pub unit_id: Option<String>,
    pub storage: Option<StorageInfo>,
    pub battery: BatteryStatus,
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

    /// Returns `true` when this device is backed by a user-configured custom folder.
    #[must_use]
    pub fn is_custom_dir(&self) -> bool {
        matches!(self.transport, DeviceTransport::CustomFolder)
    }

    /// Returns `true` when this device is mounted over MTP via GVFS.
    #[must_use]
    pub fn is_mtp(&self) -> bool {
        matches!(self.transport, DeviceTransport::Mtp { .. })
    }
}

/// Cache key for parsed `.fit` files so repeated polls do not re-parse unchanged rides.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FileCacheKey {
    pub path: PathBuf,
    pub size: u64,
    pub modified: Option<SystemTime>,
}

/// Scans for a custom device folder, a mounted Garmin Edge volume (USB Mass Storage or GVFS MTP),
/// or an unmounted Garmin USB/MTP device.
#[must_use]
pub fn detect_device(custom_dir: Option<&Path>) -> DeviceState {
    if let Some(dir) = custom_dir
        && dir.is_dir()
        && let Some(mounted) = inspect_mount_point(dir, DeviceTransport::CustomFolder)
    {
        return DeviceState::Connected(mounted);
    }

    if let Ok(mounts) = fs::read_to_string("/proc/mounts") {
        for (block_dev, mount_path) in parse_proc_mounts(&mounts) {
            if let Some(mounted) = inspect_mount_point(
                &mount_path,
                DeviceTransport::UsbMassStorage {
                    block_device: block_dev,
                },
            ) {
                return DeviceState::Connected(mounted);
            }
        }
    }

    if !has_garmin_usb_device() {
        return DeviceState::Disconnected;
    }

    if let Some(mounted) = detect_mounted_garmin_mtp() {
        return DeviceState::Connected(mounted);
    }

    if let Some(unmounted) = detect_unmounted_garmin_block() {
        return unmounted;
    }

    if let Some(unmounted) = detect_unmounted_garmin_mtp() {
        return unmounted;
    }

    DeviceState::Disconnected
}

/// Checks whether `root` looks like a Garmin mass-storage/MTP volume (or custom activities directory).
pub fn inspect_mount_point(root: &Path, transport: DeviceTransport) -> Option<MountedDevice> {
    let is_custom_dir = matches!(transport, DeviceTransport::CustomFolder);
    let is_mtp = matches!(transport, DeviceTransport::Mtp { .. });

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

    // For non-custom mounts, require a Garmin folder.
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

    let storage = query_storage(root).or_else(|| {
        if is_mtp {
            query_gio_storage(root)
        } else {
            None
        }
    });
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
        transport,
        name,
        software_version,
        unit_id,
        storage,
        battery,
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

        let copy_res = if device.is_mtp() {
            copy_file_mtp_safe(src, &dest)
        } else {
            fs::copy(src, &dest)
                .map(|_| {
                    // Flush the FAT32 destination file to reduce risk on USB unplug.
                    if let Ok(file) = File::open(&dest) {
                        let _ = file.sync_all();
                    }
                })
                .map_err(|e| e.to_string())
        };

        match copy_res {
            Ok(()) => {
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

/// Copies a file onto a GVFS MTP mount without POSIX `fchmod` permission preservation
/// (which `gvfs-mtp` FUSE rejects with `EOPNOTSUPP`), falling back to `gio copy`.
fn copy_file_mtp_safe(src: &Path, dest: &Path) -> Result<(), String> {
    let stream_res = (|| -> io::Result<()> {
        let mut reader = File::open(src)?;
        let mut writer = File::create(dest)?;
        io::copy(&mut reader, &mut writer)?;
        Ok(())
    })();

    if stream_res.is_ok() {
        return Ok(());
    }

    // Remove any 0-byte/partial file created above so `gio copy` doesn't fail with EEXIST.
    let _ = fs::remove_file(dest);

    let output = Command::new("gio").arg("copy").arg(src).arg(dest).output();
    match output {
        Ok(out) if out.status.success() => Ok(()),
        Ok(out) => {
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
            if stderr.is_empty() {
                Err(stream_res
                    .err()
                    .map_or_else(|| "gio copy failed".to_owned(), |e| e.to_string()))
            } else {
                Err(stderr)
            }
        }
        Err(_) => Err(stream_res
            .err()
            .map_or_else(|| "Copy failed".to_owned(), |e| e.to_string())),
    }
}

/// Mounts an unmounted Garmin USB block device (via `udisksctl`) or MTP device (via `gio mount`).
pub fn mount_device(target: &MountTarget) -> Result<String, String> {
    match target {
        MountTarget::BlockDevice(block_device) => mount_block_device(block_device),
        MountTarget::MtpUri(uri) => mount_mtp_device(uri),
    }
}

fn mount_block_device(block_device: &str) -> Result<String, String> {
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

fn mount_mtp_device(uri: &str) -> Result<String, String> {
    let output = Command::new("gio")
        .args(["mount", uri])
        .output()
        .map_err(|e| {
            format!(
                "Failed to run gio ({e}). Install gvfs-mtp (Arch/Omarchy) or gvfs-backends + gvfs-fuse + libglib2.0-bin (Ubuntu/Debian) to mount MTP Garmin Edge devices."
            )
        })?;

    if output.status.success() {
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        return Ok(if stdout.is_empty() {
            format!("Mounted MTP device ({uri})")
        } else {
            stdout
        });
    }

    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    let lower = stderr.to_ascii_lowercase();
    if lower.contains("already mounted") {
        return Ok(format!("MTP device already mounted ({uri})"));
    }
    if lower.contains("doesn't implement mount")
        || lower.contains("operation not supported")
        || lower.contains("not supported")
    {
        return Err(
            "MTP mount backend unavailable. Install `gvfs-mtp` (Arch/Omarchy) or `gvfs-backends` + `gvfs-fuse` (Ubuntu/Debian), then reconnect your Garmin Edge."
                .to_owned(),
        );
    }

    Err(if stderr.is_empty() {
        format!("gio mount exited with {}", output.status)
    } else {
        stderr
    })
}

/// Flushes buffers, unmounts, and safely ejects a mounted Garmin USB Mass Storage or MTP device.
pub fn eject_device(device: &MountedDevice) -> Result<String, String> {
    match &device.transport {
        DeviceTransport::CustomFolder => Err("Custom folder cannot be ejected.".to_owned()),
        DeviceTransport::UsbMassStorage { block_device } => {
            // Best-effort filesystem sync before unmount.
            let _ = Command::new("sync").status();

            let unmount = Command::new("udisksctl")
                .args(["unmount", "-b", block_device])
                .output()
                .map_err(|e| format!("Failed to run udisksctl: {e}"))?;

            if !unmount.status.success() {
                let stderr = String::from_utf8_lossy(&unmount.stderr).trim().to_owned();
                return Err(if stderr.is_empty() {
                    format!("Failed to unmount {block_device}")
                } else {
                    stderr
                });
            }

            // Attempt power-off on the parent disk if block_dev is a partition (e.g. /dev/sdb1 -> /dev/sdb)
            // or directly on block_dev (Edge 500 often formats the whole raw disk as FAT without partitions).
            let power_off = Command::new("udisksctl")
                .args(["power-off", "-b", block_device])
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
        DeviceTransport::Mtp {
            gvfs_mount_root,
            uri,
        } => {
            let first = Command::new("gio")
                .arg("mount")
                .arg("-u")
                .arg(gvfs_mount_root)
                .output()
                .map_err(|e| format!("Failed to run gio: {e}"))?;

            if first.status.success() {
                return Ok(format!(
                    "{} unmounted safely. You may unplug USB.",
                    device.name
                ));
            }
            let mut last_err = String::from_utf8_lossy(&first.stderr).trim().to_owned();

            if let Some(mtp_uri) = uri.as_deref()
                && let Ok(retry) = Command::new("gio").args(["mount", "-u", mtp_uri]).output()
            {
                if retry.status.success() {
                    return Ok(format!(
                        "{} unmounted safely. You may unplug USB.",
                        device.name
                    ));
                }
                let retry_err = String::from_utf8_lossy(&retry.stderr).trim().to_owned();
                if !retry_err.is_empty() {
                    last_err = retry_err;
                }
            }

            Err(if last_err.is_empty() {
                format!("Failed to unmount MTP device {}", device.name)
            } else {
                last_err
            })
        }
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

/// Fallback storage query via `gio info -f` for GVFS MTP mounts where `df` returns 0/error.
fn query_gio_storage(path: &Path) -> Option<StorageInfo> {
    let output = Command::new("gio")
        .args(["info", "-f"])
        .arg(path)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_gio_filesystem_info(&stdout)
}

fn parse_gio_filesystem_info(stdout: &str) -> Option<StorageInfo> {
    let mut size: Option<u64> = None;
    let mut free: Option<u64> = None;
    let mut used: Option<u64> = None;
    for line in stdout.lines() {
        let trimmed = line.trim();
        if let Some(val) = trimmed.strip_prefix("filesystem::size:") {
            size = val.trim().parse::<u64>().ok();
        } else if let Some(val) = trimmed.strip_prefix("filesystem::free:") {
            free = val.trim().parse::<u64>().ok();
        } else if let Some(val) = trimmed.strip_prefix("filesystem::used:") {
            used = val.trim().parse::<u64>().ok();
        }
    }
    let total_bytes = size.filter(|&v| v > 0)?;
    let avail_bytes = free.unwrap_or_else(|| total_bytes.saturating_sub(used.unwrap_or(0)));
    let used_bytes = used.unwrap_or_else(|| total_bytes.saturating_sub(avail_bytes));
    Some(StorageInfo {
        total_bytes,
        used_bytes,
        avail_bytes,
    })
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

/// Attached Garmin USB device info discovered from `/sys/bus/usb/devices`.
#[derive(Clone, Debug, PartialEq, Eq)]
struct SysfsGarminUsb {
    busnum: u32,
    devnum: u32,
    product: Option<String>,
    is_mass_storage: bool,
    has_ptp_mtp_interface: bool,
}

impl SysfsGarminUsb {
    fn unix_device_path(&self) -> String {
        format!("/dev/bus/usb/{:03}/{:03}", self.busnum, self.devnum)
    }

    fn mtp_usb_uri(&self) -> String {
        format!("mtp://[usb:{:03},{:03}]/", self.busnum, self.devnum)
    }

    /// Returns `true` when this Garmin USB device is a plausible MTP candidate (excluding
    /// USB Mass Storage drives and non-storage Garmin peripherals like ANT+ USB sticks).
    fn is_mtp_candidate(&self) -> bool {
        if self.is_mass_storage {
            return false;
        }
        let prod_lower = self.product.as_deref().unwrap_or("").to_ascii_lowercase();
        if prod_lower.contains("ant")
            || prod_lower.contains("usbstick")
            || prod_lower.contains("dongle")
        {
            return false;
        }
        if self.has_ptp_mtp_interface {
            return true;
        }
        prod_lower.contains("edge")
            || prod_lower.contains("forerunner")
            || prod_lower.contains("fenix")
            || prod_lower.contains("epix")
            || prod_lower.contains("garmin")
    }
}

/// Fast pure-sysfs pre-check that returns `true` if a Garmin USB device (`091e`) is
/// attached, avoiding spawning `lsblk` / `gio` on every 4-second tray poll while idle.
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

/// Enumerates attached Garmin (`091e`) USB devices from sysfs along with bus/dev addresses
/// and whether the device exposes a USB Mass Storage interface (`bInterfaceClass == 08`).
fn list_garmin_usb_devices_in(usb_devices_root: &Path) -> Vec<SysfsGarminUsb> {
    let Ok(entries) = fs::read_dir(usb_devices_root) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for entry in entries.flatten() {
        let dev_path = entry.path();
        let Ok(vendor) = fs::read_to_string(dev_path.join("idVendor")) else {
            continue;
        };
        if !vendor.trim().eq_ignore_ascii_case(GARMIN_USB_VENDOR_ID) {
            continue;
        }
        let Ok(bus_str) = fs::read_to_string(dev_path.join("busnum")) else {
            continue;
        };
        let Ok(dev_str) = fs::read_to_string(dev_path.join("devnum")) else {
            continue;
        };
        let (Ok(busnum), Ok(devnum)) =
            (bus_str.trim().parse::<u32>(), dev_str.trim().parse::<u32>())
        else {
            continue;
        };
        let product = fs::read_to_string(dev_path.join("product"))
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());

        // Inspect interface children (e.g. `1-2:1.0/bInterfaceClass`) to distinguish UMS (08)
        // from MTP / PTP (06) or vendor-specific MTP (ff with MTP interface descriptor).
        let mut has_mass_storage = false;
        let mut has_non_mass_storage = false;
        let mut has_ptp_mtp_interface = false;
        if let Ok(children) = fs::read_dir(&dev_path) {
            for child in children.flatten() {
                let child_path = child.path();
                if let Ok(class) = fs::read_to_string(child_path.join("bInterfaceClass")) {
                    let c = class.trim().to_ascii_lowercase();
                    if c == "08" {
                        has_mass_storage = true;
                    } else if c == "06" {
                        has_non_mass_storage = true;
                        has_ptp_mtp_interface = true;
                    } else if !c.is_empty() {
                        has_non_mass_storage = true;
                    }
                }
                if let Ok(iface) = fs::read_to_string(child_path.join("interface"))
                    && iface.to_ascii_lowercase().contains("mtp")
                {
                    has_ptp_mtp_interface = true;
                }
            }
        }

        found.push(SysfsGarminUsb {
            busnum,
            devnum,
            product,
            is_mass_storage: has_mass_storage && !has_non_mass_storage,
            has_ptp_mtp_interface,
        });
    }
    found
}

/// Resolves the current user's GVFS FUSE root directory (typically `/run/user/$UID/gvfs`).
fn gvfs_mount_base_dir() -> Option<PathBuf> {
    if let Some(runtime_dir) = std::env::var_os("XDG_RUNTIME_DIR") {
        let candidate = PathBuf::from(runtime_dir).join("gvfs");
        if candidate.is_dir() {
            return Some(candidate);
        }
    }
    // Fallback via `/proc/self/status` real UID when XDG_RUNTIME_DIR is unset.
    if let Ok(status) = fs::read_to_string("/proc/self/status") {
        for line in status.lines() {
            if let Some(rest) = line.strip_prefix("Uid:")
                && let Some(uid) = rest.split_whitespace().next()
            {
                let candidate = PathBuf::from(format!("/run/user/{uid}/gvfs"));
                if candidate.is_dir() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

/// Scans the user's GVFS FUSE directory for an already-mounted Garmin MTP device.
fn detect_mounted_garmin_mtp() -> Option<MountedDevice> {
    let base = gvfs_mount_base_dir()?;
    detect_mounted_garmin_mtp_in(&base)
}

/// Scans `gvfs_root` (e.g. `/run/user/1000/gvfs`) for `mtp:*` directories containing a Garmin
/// device tree either directly or inside a storage root (`Primary`, `Internal Storage`, etc.).
fn detect_mounted_garmin_mtp_in(gvfs_root: &Path) -> Option<MountedDevice> {
    let entries = fs::read_dir(gvfs_root).ok()?;
    let mut mtp_dirs: Vec<(String, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = entry.path();
            if name.to_ascii_lowercase().starts_with("mtp:") && path.is_dir() {
                Some((name, path))
            } else {
                None
            }
        })
        .collect();
    mtp_dirs.sort_by(|a, b| a.0.cmp(&b.0));

    for (dir_name, mtp_root) in mtp_dirs {
        let uri = gvfs_dir_to_mtp_uri(&dir_name);
        let transport = DeviceTransport::Mtp {
            gvfs_mount_root: mtp_root.clone(),
            uri,
        };

        // 1. Direct `Garmin/` at mount root.
        if let Some(mounted) = inspect_mount_point(&mtp_root, transport.clone()) {
            return Some(mounted);
        }

        // 2. Standard MTP storage roots (`Primary/GARMIN/`, `Internal Storage/GARMIN/`, etc.).
        if let Ok(storage_entries) = fs::read_dir(&mtp_root) {
            let mut storage_roots: Vec<PathBuf> = storage_entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .collect();
            storage_roots.sort_by_key(|p| {
                let lower = p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                let priority = match lower.as_str() {
                    "primary" => 0,
                    "internal storage" | "internal shared storage" => 1,
                    _ => 2,
                };
                (priority, lower)
            });

            for storage_root in storage_roots {
                if let Some(mounted) = inspect_mount_point(&storage_root, transport.clone()) {
                    return Some(mounted);
                }
            }
        }
    }

    None
}

/// Converts a GVFS FUSE mount directory name such as `mtp:host=Garmin_Edge_1040_3412345678`
/// into an `mtp://.../` URI.
fn gvfs_dir_to_mtp_uri(dir_name: &str) -> Option<String> {
    let rest = dir_name
        .strip_prefix("mtp:")
        .or_else(|| dir_name.strip_prefix("MTP:"))?;
    for part in rest.split(',') {
        if let Some(host) = part.strip_prefix("host=")
            && !host.is_empty()
        {
            return Some(format!("mtp://{host}/"));
        }
    }
    None
}

/// Result of inspecting `gio mount -li` for Garmin MTP volumes.
#[derive(Clone, Debug, PartialEq, Eq)]
struct GioMtpScan {
    /// First unmounted Garmin MTP volume ready to mount, if any.
    unmounted: Option<DeviceState>,
    /// USB `unix-device` paths (e.g. `/dev/bus/usb/001/012`) that GVFS already has mounted
    /// so sysfs fallback never triggers a duplicate mount on an already-mounted device.
    already_mounted_unix_devs: HashSet<String>,
    /// True if any Garmin MTP volume is already mounted in GVFS even without a `unix-device` id.
    has_any_mounted_garmin: bool,
}

/// Detects an unmounted Garmin MTP device via `gio mount -li`, with a pure-sysfs fallback
/// (`mtp://[usb:BBB,DDD]/`) for minimal sessions where GVFS volume monitors are not yet running.
fn detect_unmounted_garmin_mtp() -> Option<DeviceState> {
    let sysfs_garmin = list_garmin_usb_devices_in(Path::new("/sys/bus/usb/devices"));
    let garmin_usb_devs: HashSet<String> = sysfs_garmin
        .iter()
        .map(SysfsGarminUsb::unix_device_path)
        .collect();

    let mut already_mounted_unix_devs = HashSet::new();
    let mut has_any_mounted_garmin = false;

    if let Ok(output) = Command::new("gio").args(["mount", "-li"]).output()
        && output.status.success()
    {
        let stdout = String::from_utf8_lossy(&output.stdout);
        let scan = parse_gio_garmin_mtp(&stdout, &garmin_usb_devs);
        if let Some(found) = scan.unmounted {
            return Some(found);
        }
        already_mounted_unix_devs = scan.already_mounted_unix_devs;
        has_any_mounted_garmin = scan.has_any_mounted_garmin;
    }

    // Fallback: if sysfs reports an attached MTP-capable Garmin USB device that GVFS has NOT
    // already mounted, synthesize the standard GVFS USB MTP URI so `gio mount` can mount it.
    if has_any_mounted_garmin && already_mounted_unix_devs.is_empty() {
        return None;
    }
    detect_unmounted_garmin_mtp_from_sysfs(&sysfs_garmin, &already_mounted_unix_devs)
}

fn detect_unmounted_garmin_mtp_from_sysfs(
    devices: &[SysfsGarminUsb],
    already_mounted_unix_devs: &HashSet<String>,
) -> Option<DeviceState> {
    let dev = devices.iter().find(|d| {
        d.is_mtp_candidate() && !already_mounted_unix_devs.contains(&d.unix_device_path())
    })?;
    let model = dev
        .product
        .as_deref()
        .map(normalize_garmin_model_name)
        .unwrap_or_else(|| "Garmin Edge".to_owned());
    Some(DeviceState::Unmounted {
        target: MountTarget::MtpUri(dev.mtp_usb_uri()),
        label: "MTP".to_owned(),
        model,
    })
}

fn normalize_garmin_model_name(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "Garmin Edge".to_owned();
    }
    if trimmed.to_ascii_lowercase().contains("garmin") {
        trimmed.to_owned()
    } else {
        format!("Garmin {trimmed}")
    }
}

/// Parses `gio mount -li` output for Garmin MTP `Volume(...)` entries (both top-level and
/// nested under `Drive(...)`), distinguishing unmounted volumes from already-mounted ones.
fn parse_gio_garmin_mtp(stdout: &str, garmin_unix_devices: &HashSet<String>) -> GioMtpScan {
    #[derive(Default)]
    struct GioVolume {
        indent: usize,
        name: String,
        is_mtp: bool,
        activation_root: Option<String>,
        unix_device: Option<String>,
        has_mount: bool,
        can_mount: bool,
    }

    let mut volumes: Vec<GioVolume> = Vec::new();
    let mut current: Option<GioVolume> = None;

    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let indent = line.len() - line.trim_start().len();

        // Close any active volume when indentation returns to or above its header level.
        if let Some(vol) = &current
            && indent <= vol.indent
            && let Some(finished) = current.take()
        {
            volumes.push(finished);
        }

        // Start a new Volume block at any indent (top-level or nested under Drive(...)).
        if let Some(after_prefix) = trimmed.strip_prefix("Volume(")
            && let Some((_, rest)) = after_prefix.split_once("):")
        {
            current = Some(GioVolume {
                indent,
                name: rest.trim().to_owned(),
                can_mount: true,
                ..GioVolume::default()
            });
            continue;
        }

        let Some(vol) = current.as_mut() else {
            continue;
        };

        if let Some(val) = trimmed.strip_prefix("Type:") {
            if val.to_ascii_lowercase().contains("mtp") {
                vol.is_mtp = true;
            }
        } else if let Some(val) = trimmed.strip_prefix("activation_root=") {
            let uri = val.trim();
            if uri.to_ascii_lowercase().starts_with("mtp://") {
                vol.is_mtp = true;
                vol.activation_root = Some(uri.to_owned());
            }
        } else if let Some(val) = trimmed.strip_prefix("unix-device:") {
            let dev = val.trim().trim_matches('\'').trim_matches('"');
            if !dev.is_empty() {
                vol.unix_device = Some(dev.to_owned());
            }
        } else if trimmed.starts_with("Mount(") {
            vol.has_mount = true;
        } else if let Some(val) = trimmed.strip_prefix("can_mount=") {
            vol.can_mount = val.trim() != "0";
        }
    }
    if let Some(vol) = current {
        volumes.push(vol);
    }

    let mut scan = GioMtpScan {
        unmounted: None,
        already_mounted_unix_devs: HashSet::new(),
        has_any_mounted_garmin: false,
    };

    for vol in volumes {
        if !vol.is_mtp {
            continue;
        }
        let name_lower = vol.name.to_ascii_lowercase();
        let uri_lower = vol
            .activation_root
            .as_deref()
            .unwrap_or("")
            .to_ascii_lowercase();
        let matches_usb = vol
            .unix_device
            .as_deref()
            .is_some_and(|d| garmin_unix_devices.contains(d));
        let is_garmin = matches_usb
            || name_lower.contains("garmin")
            || name_lower.contains("edge")
            || name_lower.contains("forerunner")
            || uri_lower.contains("garmin")
            || uri_lower.contains("edge");

        if !is_garmin {
            continue;
        }

        if vol.has_mount {
            scan.has_any_mounted_garmin = true;
            if let Some(dev) = vol.unix_device {
                scan.already_mounted_unix_devs.insert(dev);
            }
            continue;
        }

        if scan.unmounted.is_none()
            && vol.can_mount
            && let Some(uri) = vol.activation_root
        {
            let model = normalize_garmin_model_name(&vol.name);
            scan.unmounted = Some(DeviceState::Unmounted {
                target: MountTarget::MtpUri(uri),
                label: "MTP".to_owned(),
                model,
            });
        }
    }

    scan
}

fn detect_unmounted_garmin_block() -> Option<DeviceState> {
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
                target: MountTarget::BlockDevice(format!("/dev/{}", dev.name)),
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

        let found = inspect_mount_point(
            dir.path(),
            DeviceTransport::UsbMassStorage {
                block_device: "/dev/sdb".into(),
            },
        )
        .expect("should detect");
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

        let mounted = inspect_mount_point(
            dev_dir.path(),
            DeviceTransport::UsbMassStorage {
                block_device: "/dev/sdb".into(),
            },
        )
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

    #[test]
    fn detects_mounted_gvfs_mtp_edge_1040_primary_layout() {
        let gvfs = tempfile::tempdir().expect("tempdir");
        let mtp_root = gvfs.path().join("mtp:host=Garmin_Edge_1040_3412345678");
        let sd_garmin = mtp_root.join("SD Card").join("GARMIN").join("Activity");
        let primary_garmin = mtp_root.join("Primary").join("GARMIN");
        fs::create_dir_all(&sd_garmin).expect("mkdir sd");
        fs::create_dir_all(primary_garmin.join("Activity")).expect("mkdir primary");
        fs::write(
            primary_garmin.join("GarminDevice.xml"),
            "<Device><Model><Description>Edge 1040</Description><SoftwareVersion>2419</SoftwareVersion></Model><Id>3412345678</Id></Device>",
        )
        .expect("write xml");

        let found = detect_mounted_garmin_mtp_in(gvfs.path()).expect("should detect MTP Edge 1040");
        assert!(found.is_mtp());
        assert!(!found.is_custom_dir());
        assert_eq!(found.display_title(), "Garmin Edge 1040 (v24.19)");
        assert_eq!(found.unit_id.as_deref(), Some("3412345678"));
        assert_eq!(found.mount_point, mtp_root.join("Primary"));
        assert_eq!(found.activities_dir, primary_garmin.join("Activity"));
        assert_eq!(
            found.transport,
            DeviceTransport::Mtp {
                gvfs_mount_root: mtp_root,
                uri: Some("mtp://Garmin_Edge_1040_3412345678/".to_owned()),
            }
        );

        // Verify MTP-safe course copying writes to NewFiles without POSIX fchmod errors.
        let src_dir = tempfile::tempdir().expect("src tempdir");
        let gpx = src_dir.path().join("Gravel Loop.gpx");
        fs::write(&gpx, b"<gpx version=\"1.1\"/>").expect("write gpx");
        let report = send_course_files(&found, &[gpx]).expect("send course over MTP");
        assert_eq!(report.copied, vec!["Gravel Loop.gpx".to_owned()]);
        assert_eq!(
            fs::read(found.new_files_dir.join("Gravel Loop.gpx")).expect("read copied"),
            b"<gpx version=\"1.1\"/>"
        );
    }

    #[test]
    fn parses_gio_mount_li_for_unmounted_garmin_mtp_volumes() {
        let output = "\
Volume(0): Pixel 9
  Type: GProxyVolume (GProxyVolumeMonitorMTP)
  ids:
   unix-device: '/dev/bus/usb/001/004'
  activation_root=mtp://Google_Pixel_9_ABC/
  can_mount=1
Volume(1): Edge 540
  Type: GProxyVolume (GProxyVolumeMonitorMTP)
  ids:
   unix-device: '/dev/bus/usb/001/009'
  activation_root=mtp://Garmin_Edge_540_111111/
  can_mount=1
  Mount(0): Edge 540 -> mtp://Garmin_Edge_540_111111/
    Type: GProxyShadowMount (GProxyVolumeMonitorMTP)
Volume(2): Edge 1040
  Type: GProxyVolume (GProxyVolumeMonitorMTP)
  ids:
   unix-device: '/dev/bus/usb/001/012'
  activation_root=mtp://Garmin_Edge_1040_3412345678/
  can_mount=1
";
        let scan = parse_gio_garmin_mtp(output, &HashSet::new());
        assert_eq!(
            scan.unmounted,
            Some(DeviceState::Unmounted {
                target: MountTarget::MtpUri("mtp://Garmin_Edge_1040_3412345678/".to_owned()),
                label: "MTP".to_owned(),
                model: "Garmin Edge 1040".to_owned(),
            })
        );
        assert!(scan.has_any_mounted_garmin);
        assert!(
            scan.already_mounted_unix_devs
                .contains("/dev/bus/usb/001/009")
        );

        // Nested Volume(...) under Drive(...) is parsed properly too.
        let nested = "\
Drive(0): Garmin Edge 840
  Type: GProxyDrive (GProxyVolumeMonitorMTP)
  Volume(0): Edge 840
    Type: GProxyVolume (GProxyVolumeMonitorMTP)
    ids:
     unix-device: '/dev/bus/usb/001/021'
    activation_root=mtp://Garmin_Edge_840_999999/
    can_mount=1
";
        let nested_scan = parse_gio_garmin_mtp(nested, &HashSet::new());
        assert_eq!(
            nested_scan.unmounted,
            Some(DeviceState::Unmounted {
                target: MountTarget::MtpUri("mtp://Garmin_Edge_840_999999/".to_owned()),
                label: "MTP".to_owned(),
                model: "Garmin Edge 840".to_owned(),
            })
        );

        // Generic volume name matched via sysfs Garmin unix-device path.
        let generic = "\
Volume(0): MTP Device
  Type: GProxyVolume (GProxyVolumeMonitorMTP)
  ids:
   unix-device: '/dev/bus/usb/002/015'
  activation_root=mtp://%5Busb%3A002%2C015%5D/
  can_mount=1
";
        let mut garmin_devs = HashSet::new();
        garmin_devs.insert("/dev/bus/usb/002/015".to_owned());
        let matched = parse_gio_garmin_mtp(generic, &garmin_devs)
            .unmounted
            .expect("should match via USB id");
        assert_eq!(
            matched,
            DeviceState::Unmounted {
                target: MountTarget::MtpUri("mtp://%5Busb%3A002%2C015%5D/".to_owned()),
                label: "MTP".to_owned(),
                model: "Garmin MTP Device".to_owned(),
            }
        );
    }

    #[test]
    fn sysfs_fallback_distinguishes_ums_ant_stick_and_mtp_garmin_usb() {
        let root = tempfile::tempdir().expect("tempdir");

        // Edge 500 (USB Mass Storage, class 08) must NOT be treated as MTP.
        let ums = root.path().join("1-1");
        fs::create_dir_all(ums.join("1-1:1.0")).expect("mkdir ums");
        fs::write(ums.join("idVendor"), "091e\n").expect("vendor");
        fs::write(ums.join("busnum"), "1\n").expect("bus");
        fs::write(ums.join("devnum"), "5\n").expect("dev");
        fs::write(ums.join("product"), "Edge 500\n").expect("product");
        fs::write(ums.join("1-1:1.0").join("bInterfaceClass"), "08\n").expect("class");

        // Garmin ANT+ USB Stick (class ff) must NOT be treated as an MTP Edge unit.
        let ant = root.path().join("1-3");
        fs::create_dir_all(ant.join("1-3:1.0")).expect("mkdir ant");
        fs::write(ant.join("idVendor"), "091e\n").expect("vendor");
        fs::write(ant.join("busnum"), "1\n").expect("bus");
        fs::write(ant.join("devnum"), "8\n").expect("dev");
        fs::write(ant.join("product"), "ANT USBStick2\n").expect("product");
        fs::write(ant.join("1-3:1.0").join("bInterfaceClass"), "ff\n").expect("class");

        let only_non_mtp = list_garmin_usb_devices_in(root.path());
        assert_eq!(only_non_mtp.len(), 2);
        assert!(detect_unmounted_garmin_mtp_from_sysfs(&only_non_mtp, &HashSet::new()).is_none());

        // Edge 1050 (MTP, class 06) synthesizes standard GVFS USB MTP URI.
        let mtp = root.path().join("1-2");
        fs::create_dir_all(mtp.join("1-2:1.0")).expect("mkdir mtp");
        fs::write(mtp.join("idVendor"), "091e\n").expect("vendor");
        fs::write(mtp.join("busnum"), "1\n").expect("bus");
        fs::write(mtp.join("devnum"), "12\n").expect("dev");
        fs::write(mtp.join("product"), "Edge 1050\n").expect("product");
        fs::write(mtp.join("1-2:1.0").join("bInterfaceClass"), "06\n").expect("class");

        let all = list_garmin_usb_devices_in(root.path());
        let found = detect_unmounted_garmin_mtp_from_sysfs(&all, &HashSet::new())
            .expect("should detect Edge 1050");
        assert_eq!(
            found,
            DeviceState::Unmounted {
                target: MountTarget::MtpUri("mtp://[usb:001,012]/".to_owned()),
                label: "MTP".to_owned(),
                model: "Garmin Edge 1050".to_owned(),
            }
        );

        // Already-mounted USB device reported by GVFS must NOT be emitted again by sysfs fallback.
        let mut already_mounted = HashSet::new();
        already_mounted.insert("/dev/bus/usb/001/012".to_owned());
        assert!(detect_unmounted_garmin_mtp_from_sysfs(&all, &already_mounted).is_none());
    }

    #[test]
    fn parses_gio_filesystem_info_and_gvfs_uri() {
        let info = "\
attributes:
  filesystem::size: 32212254720
  filesystem::free: 21474836480
  filesystem::type: mtp
";
        let storage = parse_gio_filesystem_info(info).expect("parse gio info");
        assert_eq!(storage.total_bytes, 32_212_254_720);
        assert_eq!(storage.avail_bytes, 21_474_836_480);
        assert_eq!(storage.used_bytes, 10_737_418_240);

        assert_eq!(
            gvfs_dir_to_mtp_uri("mtp:host=Garmin_Edge_1040_3412345678").as_deref(),
            Some("mtp://Garmin_Edge_1040_3412345678/")
        );
    }
}
