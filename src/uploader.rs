//! Background worker orchestrating Garmin Connect authentication, MFA, FIT uploads,
//! and device mount/eject operations via `helper/garmin_helper.py` (executed inside a
//! private `python3 -m venv` verified with `pip --require-hashes`) and `helper/strava_helper.py`.

use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use fastframe_shell::Waker;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::archive::{self, BackupBatchReport, DeleteBatchReport};
use crate::device::{
    self, CourseFile, CourseSendReport, DeviceState, FileCacheKey, MountTarget, MountedDevice,
};
use crate::fit::{self, ActivityFile, ActivityTelemetry};
use crate::ledger::{GarminProfile, GearItem, RideMetadata};
use crate::map_tiles::{self, DecodedTile, TileKey};
use crate::onepassword::{self, OpCredentials, OpLookupResult};

/// Embedded fallback copies of the Python helpers (and SHA-256 hash-locked Garmin
/// requirements) so the binary stays self-contained and enforces exact hash-verified
/// Python dependencies without requiring `uv` on end-user machines.
const EMBEDDED_GARMIN_HELPER: &str = include_str!("../helper/garmin_helper.py");
const EMBEDDED_GARMIN_REQS: &str = include_str!("../helper/garmin_requirements.txt");
const EMBEDDED_STRAVA_HELPER: &str = include_str!("../helper/strava_helper.py");

/// Single ride queued for upload to Garmin Connect and/or Strava.
#[derive(Clone, Debug)]
pub struct UploadItem {
    pub sha256: String,
    pub filename: String,
    pub path: PathBuf,
    pub metadata: RideMetadata,
    pub upload_garmin: bool,
    pub upload_strava: bool,
}

/// Summary of an existing activity returned by Garmin Connect for reconciliation.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct RemoteActivity {
    #[serde(default)]
    pub activity_id: Option<String>,
    #[serde(default)]
    pub name: String,
    pub start_utc_secs: i64,
    #[serde(default)]
    pub duration_secs: Option<f64>,
    #[serde(default)]
    pub distance_m: Option<f64>,
}

/// Payload sent to `garmin_helper.py` to create or update a Garmin Connect gear item.
#[derive(Clone, Debug, Serialize)]
pub struct GarminGearPayload {
    pub gear_type: String,
    pub name: String,
    pub brand: String,
    pub model: String,
    pub first_use_date: String,
    pub max_distance_km: Option<f64>,
    pub notes: String,
}

/// Commands sent from the UI thread to the background worker.
#[derive(Debug)]
pub enum WorkerCommand {
    CheckStatus,
    Login {
        email: String,
        password: String,
    },
    Logout,
    FetchGarminGear,
    CreateGarminGear(GarminGearPayload),
    UpdateGarminGear {
        uuid: String,
        payload: GarminGearPayload,
    },
    SetGarminGearStatus {
        uuid: String,
        status: String,
    },
    DeleteGarminGear {
        uuid: String,
    },
    UploadBatch(Vec<UploadItem>),
    ReconcileActivities {
        start_date: String,
        end_date: String,
    },
    CheckStravaStatus,
    SaveStravaConfig {
        client_id: String,
        client_secret: String,
    },
    RefreshStravaGear,
    DisconnectStrava,
    Shutdown,
}

/// Events sent from the background worker back to the UI thread.
#[derive(Debug)]
pub enum WorkerEvent {
    AuthStatus {
        authenticated: bool,
        display_name: Option<String>,
        profile: Option<GarminProfile>,
        error: Option<String>,
    },
    LoginFinished {
        ok: bool,
        display_name: Option<String>,
        profile: Option<GarminProfile>,
        error: Option<String>,
    },
    MfaRequired,
    LogoutFinished {
        ok: bool,
        error: Option<String>,
    },
    UploadStarted {
        sha256: String,
        filename: String,
        index: usize,
        total: usize,
    },
    UploadFinished {
        sha256: String,
        filename: String,
        garmin: Option<Result<UploadSuccess, String>>,
        strava: Option<Result<UploadSuccess, String>>,
    },
    BatchFinished {
        uploaded: usize,
        duplicates: usize,
        failed: usize,
    },
    ReconcileFinished(Result<Vec<RemoteActivity>, String>),
    GarminGearLoaded(Result<Vec<GearItem>, String>),
    GarminGearMutated {
        action: String,
        deleted_uuid: Option<String>,
        result: Result<(), String>,
    },
    StravaStatus {
        configured: bool,
        authenticated: bool,
        client_id: String,
        has_secret: bool,
        athlete_name: Option<String>,
        bikes: Vec<GearItem>,
        error: Option<String>,
    },
    StravaConfigSaved {
        ok: bool,
        configured: bool,
        client_id: String,
        has_secret: bool,
        error: Option<String>,
    },
    StravaAuthUrl(String),
    StravaConnectFinished {
        ok: bool,
        athlete_name: Option<String>,
        bikes: Vec<GearItem>,
        error: Option<String>,
    },
    StravaGearLoaded(Result<Vec<GearItem>, String>),
    StravaDisconnected(Result<(), String>),
    MountFinished(Result<String, String>),
    EjectFinished(Result<String, String>),
    DeviceScanned {
        state: DeviceState,
        activities: Vec<ActivityFile>,
        courses: Vec<CourseFile>,
    },
    ArchiveScanned {
        dir: PathBuf,
        activities: Vec<ActivityFile>,
    },
    BackupFinished {
        report: BackupBatchReport,
        automatic: bool,
    },
    ActivitiesDeleted(DeleteBatchReport),
    CoursesSent(Result<CourseSendReport, String>),
    CourseDeleted(Result<String, String>),
    CourseFilesPicked(Result<Vec<PathBuf>, String>),
    TelemetryLoaded {
        sha256: String,
        result: Result<ActivityTelemetry, String>,
    },
    MapTileLoaded {
        key: TileKey,
        result: Result<DecodedTile, String>,
    },
    GpxExported(Result<Option<PathBuf>, String>),
    OpLookupFinished(Result<OpLookupResult, String>),
    OpItemFinished(Result<OpCredentials, String>),
    OpOtpFinished(Result<String, String>),
}

/// Result details for a successfully uploaded (or already-present) activity.
#[derive(Clone, Debug)]
pub struct UploadSuccess {
    pub duplicate: bool,
    pub activity_id: Option<String>,
    pub warning: Option<String>,
}

enum ScanRequest {
    Scan(Option<PathBuf>),
    Shutdown,
}

/// Handle held by the UI to talk to the background worker.
pub struct WorkerHandle {
    cmd_tx: Sender<WorkerCommand>,
    scan_tx: Sender<ScanRequest>,
    mfa_tx: Sender<Option<String>>,
    evt_tx: Sender<WorkerEvent>,
    evt_rx: Receiver<WorkerEvent>,
    waker: Waker,
    scan_in_flight: Arc<AtomicBool>,
    archive_scan_in_flight: Arc<AtomicBool>,
    strava_helper: PathBuf,
    strava_state_file: PathBuf,
}

impl WorkerHandle {
    /// Spawns the persistent background worker and USB scanner threads.
    #[must_use]
    pub fn spawn(state_dir: PathBuf, waker: Waker) -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (scan_tx, scan_rx) = mpsc::channel();
        let (mfa_tx, mfa_rx) = mpsc::channel();
        let (evt_tx, evt_rx) = mpsc::channel();

        let token_dir = state_dir.join("garmin_tokens");
        let (garmin_helper, garmin_requirements) = resolve_garmin_files(&state_dir);
        let garmin_runtime = GarminRuntime {
            helper_path: garmin_helper,
            requirements_path: garmin_requirements,
            venv_dir: state_dir.join("garmin_venv"),
            token_dir,
        };
        let strava_helper =
            resolve_single_helper(&state_dir, "strava_helper.py", EMBEDDED_STRAVA_HELPER);
        let strava_state_file = state_dir.join("strava_tokens.json");

        let worker_tx = evt_tx.clone();
        let worker_waker = waker.clone();
        let worker_strava_helper = strava_helper.clone();
        let worker_strava_state = strava_state_file.clone();
        thread::Builder::new()
            .name("edgesync-worker".into())
            .spawn(move || {
                worker_loop(
                    cmd_rx,
                    mfa_rx,
                    worker_tx,
                    worker_waker,
                    garmin_runtime,
                    worker_strava_helper,
                    worker_strava_state,
                );
            })
            .expect("spawn edgesync worker thread");

        let scan_in_flight = Arc::new(AtomicBool::new(false));
        let scanner_tx = evt_tx.clone();
        let scanner_waker = waker.clone();
        let scanner_in_flight = scan_in_flight.clone();
        thread::Builder::new()
            .name("edgesync-scanner".into())
            .spawn(move || {
                scanner_loop(scan_rx, scanner_tx, scanner_waker, scanner_in_flight);
            })
            .expect("spawn edgesync scanner thread");

        Self {
            cmd_tx,
            scan_tx,
            mfa_tx,
            evt_tx,
            evt_rx,
            waker,
            scan_in_flight,
            archive_scan_in_flight: Arc::new(AtomicBool::new(false)),
            strava_helper,
            strava_state_file,
        }
    }

    pub fn send(&self, cmd: WorkerCommand) {
        if matches!(cmd, WorkerCommand::Shutdown) {
            let _ = self.scan_tx.send(ScanRequest::Shutdown);
        }
        let _ = self.cmd_tx.send(cmd);
    }

    /// Runs the Strava browser OAuth2 loopback flow on its own dedicated thread so it
    /// never blocks Garmin Connect calls or USB device scans.
    pub fn connect_strava_async(&self) {
        let tx = self.evt_tx.clone();
        let waker = self.waker.clone();
        let helper = self.strava_helper.clone();
        let state_file = self.strava_state_file.clone();
        let _ = thread::Builder::new()
            .name("edgesync-strava-oauth".into())
            .spawn(move || {
                run_strava_oauth(&helper, &state_file, &tx, &waker);
            });
    }

    /// Queues a non-blocking USB mount & `.fit` scan on the persistent `edgesync-scanner`
    /// thread (no per-poll OS thread creation).
    pub fn scan_device_async(&self, custom_dir: Option<PathBuf>) {
        if self
            .scan_in_flight
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        if self.scan_tx.send(ScanRequest::Scan(custom_dir)).is_err() {
            self.scan_in_flight.store(false, Ordering::Release);
        }
    }

    /// Scans the user's local `.fit` backup archive on a background thread for offline browsing.
    pub fn scan_archive_async(&self, archive_dir: PathBuf, cache_file: PathBuf) {
        if self
            .archive_scan_in_flight
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        let tx = self.evt_tx.clone();
        let waker = self.waker.clone();
        let in_flight = self.archive_scan_in_flight.clone();
        let res = thread::Builder::new()
            .name("edgesync-archive-scan".into())
            .spawn(move || {
                let activities =
                    archive::scan_archive_activities_cached(&archive_dir, Some(&cache_file));
                in_flight.store(false, Ordering::Release);
                let _ = tx.send(WorkerEvent::ArchiveScanned {
                    dir: archive_dir,
                    activities,
                });
                waker.wake();
            });
        if res.is_err() {
            self.archive_scan_in_flight.store(false, Ordering::Release);
        }
    }

    /// Mounts a USB block device (`udisksctl`) or MTP device (`gio mount`) on its own thread
    /// (never blocked behind Garmin network calls).
    pub fn mount_device_async(&self, target: MountTarget) {
        let tx = self.evt_tx.clone();
        let waker = self.waker.clone();
        let _ = thread::Builder::new()
            .name("edgesync-mount".into())
            .spawn(move || {
                let res = device::mount_device(&target);
                let _ = tx.send(WorkerEvent::MountFinished(res));
                waker.wake();
            });
    }

    /// Safely unmounts and powers off a connected device on its own thread.
    pub fn eject_device_async(&self, dev: MountedDevice) {
        let tx = self.evt_tx.clone();
        let waker = self.waker.clone();
        let _ = thread::Builder::new()
            .name("edgesync-eject".into())
            .spawn(move || {
                let res = device::eject_device(&dev);
                let _ = tx.send(WorkerEvent::EjectFinished(res));
                waker.wake();
            });
    }

    /// Mirrors `.fit` activities into the local backup archive on a background thread.
    pub fn backup_activities_async(
        &self,
        activities: Vec<ActivityFile>,
        archive_root: PathBuf,
        automatic: bool,
    ) {
        let tx = self.evt_tx.clone();
        let waker = self.waker.clone();
        let _ = thread::Builder::new()
            .name("edgesync-backup".into())
            .spawn(move || {
                let report = archive::backup_activities_batch(&activities, &archive_root);
                let _ = tx.send(WorkerEvent::BackupFinished { report, automatic });
                waker.wake();
            });
    }

    /// Verifies (or creates) local backups and removes `.fit` files from the connected device.
    pub fn delete_activities_async(
        &self,
        targets: Vec<(ActivityFile, Option<PathBuf>)>,
        archive_root: PathBuf,
        backup_first: bool,
    ) {
        let tx = self.evt_tx.clone();
        let waker = self.waker.clone();
        let _ = thread::Builder::new()
            .name("edgesync-delete".into())
            .spawn(move || {
                let report = archive::safe_delete_activities(&targets, &archive_root, backup_first);
                let _ = tx.send(WorkerEvent::ActivitiesDeleted(report));
                waker.wake();
            });
    }

    /// Copies course/route files into `Garmin/NewFiles/` on the connected device.
    pub fn send_courses_async(&self, dev: MountedDevice, paths: Vec<PathBuf>) {
        let tx = self.evt_tx.clone();
        let waker = self.waker.clone();
        let _ = thread::Builder::new()
            .name("edgesync-courses-send".into())
            .spawn(move || {
                let res = device::send_course_files(&dev, &paths);
                let _ = tx.send(WorkerEvent::CoursesSent(res));
                waker.wake();
            });
    }

    /// Removes a course file from `Garmin/NewFiles/` or `Garmin/Courses/`.
    pub fn delete_course_async(&self, dev: MountedDevice, path: PathBuf) {
        let tx = self.evt_tx.clone();
        let waker = self.waker.clone();
        let _ = thread::Builder::new()
            .name("edgesync-courses-del".into())
            .spawn(move || {
                let res = device::delete_course_file(&dev, &path);
                let _ = tx.send(WorkerEvent::CourseDeleted(res));
                waker.wake();
            });
    }

    /// Opens a native file chooser dialog off the UI thread to pick `.gpx`/`.tcx`/`.fit`/`.crs` files.
    pub fn pick_course_files_async(&self) {
        let tx = self.evt_tx.clone();
        let waker = self.waker.clone();
        let _ = thread::Builder::new()
            .name("edgesync-pick-courses".into())
            .spawn(move || {
                let res = device::pick_course_files_dialog();
                let _ = tx.send(WorkerEvent::CourseFilesPicked(res));
                waker.wake();
            });
    }

    /// Lazily parses full `.fit` trackpoints, sensor metrics, and laps for one inspected activity.
    pub fn inspect_activity_async(&self, sha256: String, path: PathBuf) {
        let tx = self.evt_tx.clone();
        let waker = self.waker.clone();
        let _ = thread::Builder::new()
            .name("edgesync-fit-inspect".into())
            .spawn(move || {
                let result = fit::parse_fit_telemetry(&path);
                let _ = tx.send(WorkerEvent::TelemetryLoaded { sha256, result });
                waker.wake();
            });
    }

    /// Loads or fetches a small batch of map tiles in parallel, waking the UI as each tile lands.
    pub fn fetch_map_tiles_async(&self, cache_root: PathBuf, keys: Vec<TileKey>) {
        if keys.is_empty() {
            return;
        }
        let tx = self.evt_tx.clone();
        let waker = self.waker.clone();
        let _ = thread::Builder::new()
            .name("edgesync-map-tiles".into())
            .spawn(move || {
                // OSM Tile Usage Policy recommends at most 2 concurrent connections.
                let worker_count = keys.len().min(2);
                let next_idx = std::sync::atomic::AtomicUsize::new(0);
                std::thread::scope(|scope| {
                    for _ in 0..worker_count {
                        let next_ref = &next_idx;
                        let keys_ref = &keys;
                        let cache_ref = &cache_root;
                        let tx_ref = &tx;
                        let waker_ref = &waker;
                        scope.spawn(move || {
                            loop {
                                let i = next_ref.fetch_add(1, Ordering::Relaxed);
                                let Some(&key) = keys_ref.get(i) else {
                                    break;
                                };
                                let result = map_tiles::fetch_or_load_tile(cache_ref, key);
                                let _ = tx_ref.send(WorkerEvent::MapTileLoaded { key, result });
                                waker_ref.wake();
                            }
                        });
                    }
                });
            });
    }

    /// Opens a native save dialog and writes a full-resolution GPX 1.1 export of `fit_path`.
    pub fn export_gpx_async(
        &self,
        fit_path: PathBuf,
        suggested_name: String,
        title: String,
        sport: String,
    ) {
        let tx = self.evt_tx.clone();
        let waker = self.waker.clone();
        let _ = thread::Builder::new()
            .name("edgesync-gpx-export".into())
            .spawn(move || {
                let res = (|| -> Result<Option<PathBuf>, String> {
                    let gpx_xml = fit::export_fit_to_gpx(&fit_path, &title, &sport)?;
                    let Some(dest) = device::save_gpx_file_dialog(&suggested_name)? else {
                        return Ok(None);
                    };
                    std::fs::write(&dest, gpx_xml.as_bytes())
                        .map_err(|e| format!("Failed to write GPX file: {e}"))?;
                    Ok(Some(dest))
                })();
                let _ = tx.send(WorkerEvent::GpxExported(res));
                waker.wake();
            });
    }

    /// Runs 1Password auto-detection on its own thread (never blocks UI or login worker).
    pub fn op_detect_garmin(&self) {
        let tx = self.evt_tx.clone();
        let waker = self.waker.clone();
        let _ = thread::Builder::new()
            .name("edgesync-op".into())
            .spawn(move || {
                let res = onepassword::detect_and_fill_garmin();
                let _ = tx.send(WorkerEvent::OpLookupFinished(res));
                waker.wake();
            });
    }

    /// Fetches a specific 1Password Login item on its own thread.
    pub fn op_fetch_item(&self, item_ref: String, vault_id: Option<String>) {
        let tx = self.evt_tx.clone();
        let waker = self.waker.clone();
        let _ = thread::Builder::new()
            .name("edgesync-op".into())
            .spawn(move || {
                let res = onepassword::fetch_item_credentials(&item_ref, vault_id.as_deref());
                let _ = tx.send(WorkerEvent::OpItemFinished(res));
                waker.wake();
            });
    }

    /// Fetches a live TOTP code from a 1Password item on its own thread (works while MFA is pending).
    pub fn op_fetch_otp(&self, item_id: String, vault_id: Option<String>) {
        let tx = self.evt_tx.clone();
        let waker = self.waker.clone();
        let _ = thread::Builder::new()
            .name("edgesync-op-otp".into())
            .spawn(move || {
                let res = onepassword::fetch_item_otp(&item_id, vault_id.as_deref());
                let _ = tx.send(WorkerEvent::OpOtpFinished(res));
                waker.wake();
            });
    }

    /// Submits an MFA code (`Some(code)`) or cancels MFA (`None`).
    pub fn submit_mfa(&self, code: Option<String>) {
        let _ = self.mfa_tx.send(code);
    }

    /// Drains all queued worker events without blocking.
    pub fn drain_events(&self) -> Vec<WorkerEvent> {
        let mut events = Vec::new();
        while let Ok(evt) = self.evt_rx.try_recv() {
            events.push(evt);
        }
        events
    }
}

struct GarminRuntime {
    helper_path: PathBuf,
    requirements_path: PathBuf,
    venv_dir: PathBuf,
    token_dir: PathBuf,
}

impl GarminRuntime {
    fn has_saved_tokens(&self) -> bool {
        fs::read_dir(&self.token_dir)
            .ok()
            .and_then(|mut it| it.next())
            .is_some()
    }

    /// Ensures a private `python3` virtual environment exists and matches both the host
    /// Python major.minor version and the exact SHA-256 hash of `garmin_requirements.txt`.
    fn ensure_venv(&self) -> Result<PathBuf, String> {
        let (major, minor) = detect_host_python_version()?;
        let reqs_bytes = fs::read(&self.requirements_path).map_err(|e| {
            format!(
                "Failed to read Garmin requirements ({}): {e}",
                self.requirements_path.display()
            )
        })?;
        let reqs_sha = sha256_hex(&reqs_bytes);
        let expected_stamp = format!("v1:{major}.{minor}:{reqs_sha}");

        let venv_python = self.venv_dir.join("bin").join("python3");
        let stamp_path = self.venv_dir.join(".edgesync-venv-stamp");

        if venv_python.is_file()
            && fs::read_to_string(&stamp_path)
                .map(|s| s.trim() == expected_stamp)
                .unwrap_or(false)
        {
            return Ok(venv_python);
        }

        if self.venv_dir.exists() {
            let _ = fs::remove_dir_all(&self.venv_dir);
        }
        if let Some(parent) = self.venv_dir.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create {}: {e}", parent.display()))?;
        }

        let venv_out = Command::new("python3")
            .arg("-m")
            .arg("venv")
            .arg(&self.venv_dir)
            .output()
            .map_err(|e| {
                format!(
                    "Could not run `python3 -m venv` ({e}). Ensure Python 3.12+ and venv are installed \
                     (`sudo apt install python3-venv` on Ubuntu/Debian or `sudo pacman -S python` on Arch)."
                )
            })?;
        if !venv_out.status.success() {
            let _ = fs::remove_dir_all(&self.venv_dir);
            let stderr = String::from_utf8_lossy(&venv_out.stderr).trim().to_owned();
            return Err(format!(
                "Failed to create Garmin helper virtualenv (`python3 -m venv`). \
                 Install `python3-venv` on Ubuntu/Debian or `python` on Arch. {}",
                stderr
            ));
        }

        let pip_out = Command::new(&venv_python)
            .args([
                "-m",
                "pip",
                "install",
                "--quiet",
                "--disable-pip-version-check",
                "--no-input",
                "--require-hashes",
                "--only-binary",
                ":all:",
                "--no-deps",
                "-r",
            ])
            .arg(&self.requirements_path)
            .env("PIP_USER", "0")
            .output()
            .map_err(|e| format!("Failed to launch pip inside Garmin helper virtualenv: {e}"))?;

        if !pip_out.status.success() {
            let _ = fs::remove_dir_all(&self.venv_dir);
            let stderr = String::from_utf8_lossy(&pip_out.stderr).trim().to_owned();
            let detail = if stderr.is_empty() {
                format!("pip exited with {}", pip_out.status)
            } else {
                stderr
            };
            return Err(format!(
                "Failed to install hash-verified Garmin Connect helper dependencies: {detail}"
            ));
        }

        let _ = fs::write(&stamp_path, format!("{expected_stamp}\n"));
        Ok(venv_python)
    }

    fn helper_command(&self, extra_args: &[&str]) -> Result<Command, String> {
        let python = self.ensure_venv()?;
        let mut cmd = Command::new(python);
        cmd.arg(&self.helper_path)
            .arg("--token-dir")
            .arg(&self.token_dir);
        for arg in extra_args {
            cmd.arg(arg);
        }
        Ok(cmd)
    }
}

fn detect_host_python_version() -> Result<(u32, u32), String> {
    let output = Command::new("python3")
        .args([
            "-c",
            "import sys; print(f'{sys.version_info[0]}.{sys.version_info[1]}')",
        ])
        .output()
        .map_err(|e| {
            format!(
                "Could not launch `python3` ({e}). Python 3.12+ is required for Garmin Connect sync."
            )
        })?;
    if !output.status.success() {
        return Err("Failed to query `python3` version.".to_owned());
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let (major, minor) = parse_python_version(&text)
        .ok_or_else(|| format!("Could not parse `python3` version output: {}", text.trim()))?;
    if major < 3 || (major == 3 && minor < 12) {
        return Err(format!(
            "Python 3.12 or newer is required for Garmin Connect sync (found Python {major}.{minor})."
        ));
    }
    Ok((major, minor))
}

fn parse_python_version(raw: &str) -> Option<(u32, u32)> {
    let mut parts = raw.trim().split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next()?.parse::<u32>().ok()?;
    Some((major, minor))
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(digest.len() * 2);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

fn resolve_garmin_files(state_dir: &Path) -> (PathBuf, PathBuf) {
    let helper_name = "garmin_helper.py";
    let reqs_name = "garmin_requirements.txt";

    // 1. Packaged installs (e.g. /usr/bin/edgesync -> /usr/share/edgesync/).
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let share = dir.join("../share/edgesync");
        let script = share.join(helper_name);
        let reqs = share.join(reqs_name);
        if script.is_file() && reqs.is_file() {
            return (script, reqs);
        }
    }

    // 2. Local source checkout (`cargo run` / `mise run run`).
    let local_script = PathBuf::from("helper").join(helper_name);
    let local_reqs = PathBuf::from("helper").join(reqs_name);
    if local_script.is_file() && local_reqs.is_file() {
        return (local_script, local_reqs);
    }

    // 3. Embedded copies matching this exact binary, materialized in state_dir.
    let _ = fs::create_dir_all(state_dir);
    let target_script = materialize_if_changed(state_dir, helper_name, EMBEDDED_GARMIN_HELPER);
    let target_reqs = materialize_if_changed(state_dir, reqs_name, EMBEDDED_GARMIN_REQS);
    (target_script, target_reqs)
}

fn resolve_single_helper(state_dir: &Path, filename: &str, embedded: &str) -> PathBuf {
    // 1. Packaged installs (e.g. /usr/bin/edgesync -> /usr/share/edgesync/<filename>).
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let beside = dir.join("../share/edgesync").join(filename);
        if beside.is_file() {
            return beside;
        }
    }

    // 2. Local source checkout (`cargo run` / `mise run run`).
    let local_helper = PathBuf::from("helper").join(filename);
    if local_helper.is_file() {
        return local_helper;
    }

    // 3. Embedded helper matching this exact binary, materialized in state_dir.
    let _ = fs::create_dir_all(state_dir);
    materialize_if_changed(state_dir, filename, embedded)
}

fn materialize_if_changed(dir: &Path, filename: &str, contents: &str) -> PathBuf {
    let target = dir.join(filename);
    let needs_write = fs::read_to_string(&target)
        .map(|existing| existing != contents)
        .unwrap_or(true);
    if needs_write {
        let _ = fs::write(&target, contents);
    }
    target
}

/// Persistent USB/FIT scanner loop. Reuses a single OS thread across the lifetime
/// of the tray process and clears its `.fit` parse cache whenever no device is mounted.
fn scanner_loop(
    scan_rx: Receiver<ScanRequest>,
    evt_tx: Sender<WorkerEvent>,
    waker: Waker,
    in_flight: Arc<AtomicBool>,
) {
    let mut file_cache: HashMap<FileCacheKey, ActivityFile> = HashMap::new();
    while let Ok(req) = scan_rx.recv() {
        let mut custom_dir = match req {
            ScanRequest::Scan(dir) => dir,
            ScanRequest::Shutdown => break,
        };
        // Coalesce any queued requests so only the freshest scan runs.
        while let Ok(next) = scan_rx.try_recv() {
            match next {
                ScanRequest::Scan(dir) => custom_dir = dir,
                ScanRequest::Shutdown => {
                    in_flight.store(false, Ordering::Release);
                    return;
                }
            }
        }

        let state = device::detect_device(custom_dir.as_deref());
        let (activities, courses) = match &state {
            DeviceState::Connected(dev) => {
                let acts = device::scan_activities(&dev.activities_dir, &mut file_cache);
                let crs = device::scan_courses(dev);
                (acts, crs)
            }
            _ => {
                if !file_cache.is_empty() || file_cache.capacity() > 0 {
                    file_cache.clear();
                    file_cache.shrink_to_fit();
                }
                (Vec::new(), Vec::new())
            }
        };

        in_flight.store(false, Ordering::Release);
        let _ = evt_tx.send(WorkerEvent::DeviceScanned {
            state,
            activities,
            courses,
        });
        waker.wake();
    }
}

#[allow(clippy::too_many_arguments)]
fn worker_loop(
    cmd_rx: Receiver<WorkerCommand>,
    mfa_rx: Receiver<Option<String>>,
    evt_tx: Sender<WorkerEvent>,
    waker: Waker,
    garmin: GarminRuntime,
    strava_helper: PathBuf,
    strava_state_file: PathBuf,
) {
    let emit = |evt: WorkerEvent| {
        let _ = evt_tx.send(evt);
        waker.wake();
    };

    while let Ok(cmd) = cmd_rx.recv() {
        match cmd {
            WorkerCommand::CheckStatus => {
                // Skip bootstrapping the Python venv on startup when no Garmin tokens exist yet.
                if !garmin.has_saved_tokens() {
                    emit(WorkerEvent::AuthStatus {
                        authenticated: false,
                        display_name: None,
                        profile: None,
                        error: None,
                    });
                    continue;
                }
                match run_simple_helper(&garmin, &["status"]) {
                    Ok(resp) => emit(WorkerEvent::AuthStatus {
                        authenticated: resp.authenticated.unwrap_or(false),
                        display_name: resp.display_name,
                        profile: resp.profile,
                        error: resp.error,
                    }),
                    Err(err) => emit(WorkerEvent::AuthStatus {
                        authenticated: false,
                        display_name: None,
                        profile: None,
                        error: Some(err),
                    }),
                }
            }
            WorkerCommand::Login { email, password } => {
                while mfa_rx.try_recv().is_ok() {}
                run_interactive_login(&garmin, &email, &password, &mfa_rx, &emit);
            }
            WorkerCommand::Logout => {
                if !garmin.has_saved_tokens() {
                    emit(WorkerEvent::LogoutFinished {
                        ok: true,
                        error: None,
                    });
                    continue;
                }
                match run_simple_helper(&garmin, &["logout"]) {
                    Ok(resp) => emit(WorkerEvent::LogoutFinished {
                        ok: resp.ok.unwrap_or(false),
                        error: resp.error,
                    }),
                    Err(err) => emit(WorkerEvent::LogoutFinished {
                        ok: false,
                        error: Some(err),
                    }),
                }
            }
            WorkerCommand::FetchGarminGear => {
                let res = match run_simple_helper(&garmin, &["list-gear"]) {
                    Ok(resp) if resp.ok.unwrap_or(false) => Ok(resp.gear.unwrap_or_default()),
                    Ok(resp) => Err(resp
                        .error
                        .unwrap_or_else(|| "Failed to load Garmin gear".to_owned())),
                    Err(err) => Err(err),
                };
                emit(WorkerEvent::GarminGearLoaded(res));
            }
            WorkerCommand::CreateGarminGear(payload) => {
                let res = match serde_json::to_string(&payload) {
                    Ok(json_line) => {
                        match run_helper_with_stdin(&garmin, &["create-gear"], &json_line) {
                            Ok(resp) if resp.ok.unwrap_or(false) => Ok(()),
                            Ok(resp) => Err(resp
                                .error
                                .unwrap_or_else(|| "Failed to create Garmin gear".to_owned())),
                            Err(err) => Err(err),
                        }
                    }
                    Err(err) => Err(format!("Failed to encode gear payload: {err}")),
                };
                emit(WorkerEvent::GarminGearMutated {
                    action: "Gear added to Garmin Connect".to_owned(),
                    deleted_uuid: None,
                    result: res,
                });
            }
            WorkerCommand::UpdateGarminGear { uuid, payload } => {
                let res = match serde_json::to_string(&payload) {
                    Ok(json_line) => match run_helper_with_stdin(
                        &garmin,
                        &["update-gear", "--uuid", &uuid],
                        &json_line,
                    ) {
                        Ok(resp) if resp.ok.unwrap_or(false) => Ok(()),
                        Ok(resp) => Err(resp
                            .error
                            .unwrap_or_else(|| "Failed to update Garmin gear".to_owned())),
                        Err(err) => Err(err),
                    },
                    Err(err) => Err(format!("Failed to encode gear payload: {err}")),
                };
                emit(WorkerEvent::GarminGearMutated {
                    action: "Gear updated on Garmin Connect".to_owned(),
                    deleted_uuid: None,
                    result: res,
                });
            }
            WorkerCommand::SetGarminGearStatus { uuid, status } => {
                let label = if status.eq_ignore_ascii_case("RETIRED") {
                    "Gear retired on Garmin Connect"
                } else {
                    "Gear reactivated on Garmin Connect"
                };
                let res = match run_simple_helper(
                    &garmin,
                    &["set-gear-status", "--uuid", &uuid, "--status", &status],
                ) {
                    Ok(resp) if resp.ok.unwrap_or(false) => Ok(()),
                    Ok(resp) => Err(resp
                        .error
                        .unwrap_or_else(|| "Failed to update Garmin gear status".to_owned())),
                    Err(err) => Err(err),
                };
                emit(WorkerEvent::GarminGearMutated {
                    action: label.to_owned(),
                    deleted_uuid: None,
                    result: res,
                });
            }
            WorkerCommand::DeleteGarminGear { uuid } => {
                let res = match run_simple_helper(&garmin, &["delete-gear", "--uuid", &uuid]) {
                    Ok(resp) if resp.ok.unwrap_or(false) => Ok(()),
                    Ok(resp) => Err(resp
                        .error
                        .unwrap_or_else(|| "Failed to delete Garmin gear".to_owned())),
                    Err(err) => Err(err),
                };
                emit(WorkerEvent::GarminGearMutated {
                    action: "Gear deleted from Garmin Connect".to_owned(),
                    deleted_uuid: Some(uuid),
                    result: res,
                });
            }
            WorkerCommand::UploadBatch(items) => {
                let total = items.len();
                let mut uploaded = 0usize;
                let mut duplicates = 0usize;
                let mut failed = 0usize;

                for (index, item) in items.into_iter().enumerate() {
                    emit(WorkerEvent::UploadStarted {
                        sha256: item.sha256.clone(),
                        filename: item.filename.clone(),
                        index,
                        total,
                    });

                    let path_str = item.path.to_string_lossy().into_owned();

                    let garmin_res = if item.upload_garmin {
                        let mut args: Vec<String> = vec!["upload".into(), path_str.clone()];
                        if !item.metadata.title.trim().is_empty() {
                            args.push("--title".into());
                            args.push(item.metadata.title.trim().to_owned());
                        }
                        if !item.metadata.description.trim().is_empty() {
                            args.push("--description".into());
                            args.push(item.metadata.description.trim().to_owned());
                        }
                        if let Some(gear) = &item.metadata.garmin_gear_id
                            && !gear.trim().is_empty()
                        {
                            args.push("--gear-uuid".into());
                            args.push(gear.trim().to_owned());
                        }
                        let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
                        let res = match run_simple_helper(&garmin, &arg_refs) {
                            Ok(resp) if resp.ok.unwrap_or(false) => Ok(UploadSuccess {
                                duplicate: resp.duplicate.unwrap_or(false),
                                activity_id: resp.activity_id,
                                warning: resp.warning,
                            }),
                            Ok(resp) => Err(resp.error.unwrap_or_else(|| {
                                "Garmin Connect rejected the upload".to_owned()
                            })),
                            Err(err) => Err(err),
                        };
                        Some(res)
                    } else {
                        None
                    };

                    let strava_res = if item.upload_strava {
                        let mut args: Vec<String> = vec!["upload".into(), path_str];
                        if !item.metadata.title.trim().is_empty() {
                            args.push("--title".into());
                            args.push(item.metadata.title.trim().to_owned());
                        }
                        if !item.metadata.description.trim().is_empty() {
                            args.push("--description".into());
                            args.push(item.metadata.description.trim().to_owned());
                        }
                        if !item.metadata.sport_type.trim().is_empty() {
                            args.push("--sport-type".into());
                            args.push(
                                crate::activity_icons::ActivityIcon::strava_sport_type_for_code(
                                    &item.metadata.sport_type,
                                )
                                .to_owned(),
                            );
                        }
                        if let Some(gear) = &item.metadata.strava_gear_id
                            && !gear.trim().is_empty()
                        {
                            args.push("--gear-id".into());
                            args.push(gear.trim().to_owned());
                        }
                        if item.metadata.commute {
                            args.push("--commute".into());
                        }
                        if item.metadata.trainer {
                            args.push("--trainer".into());
                        }
                        let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
                        let res = match run_strava_helper(
                            &strava_helper,
                            &strava_state_file,
                            &arg_refs,
                            None,
                        ) {
                            Ok(resp) if resp.ok.unwrap_or(false) => Ok(UploadSuccess {
                                duplicate: resp.duplicate.unwrap_or(false),
                                activity_id: resp.activity_id,
                                warning: resp.warning,
                            }),
                            Ok(resp) => Err(resp
                                .error
                                .unwrap_or_else(|| "Strava rejected the upload".to_owned())),
                            Err(err) => Err(err),
                        };
                        Some(res)
                    } else {
                        None
                    };

                    let any_err = garmin_res.as_ref().is_some_and(Result::is_err)
                        || strava_res.as_ref().is_some_and(Result::is_err);
                    let any_new = garmin_res
                        .as_ref()
                        .is_some_and(|r| matches!(r, Ok(s) if !s.duplicate))
                        || strava_res
                            .as_ref()
                            .is_some_and(|r| matches!(r, Ok(s) if !s.duplicate));
                    if any_err {
                        failed += 1;
                    } else if any_new {
                        uploaded += 1;
                    } else {
                        duplicates += 1;
                    }

                    emit(WorkerEvent::UploadFinished {
                        sha256: item.sha256,
                        filename: item.filename,
                        garmin: garmin_res,
                        strava: strava_res,
                    });
                }

                emit(WorkerEvent::BatchFinished {
                    uploaded,
                    duplicates,
                    failed,
                });
            }
            WorkerCommand::ReconcileActivities {
                start_date,
                end_date,
            } => {
                let res = match run_simple_helper(
                    &garmin,
                    &[
                        "list-activities",
                        "--start-date",
                        &start_date,
                        "--end-date",
                        &end_date,
                    ],
                ) {
                    Ok(resp) if resp.ok.unwrap_or(false) => Ok(resp.activities.unwrap_or_default()),
                    Ok(resp) => Err(resp
                        .error
                        .unwrap_or_else(|| "Failed to list Garmin Connect activities".to_owned())),
                    Err(err) => Err(err),
                };
                emit(WorkerEvent::ReconcileFinished(res));
            }
            WorkerCommand::CheckStravaStatus => {
                match run_strava_helper(&strava_helper, &strava_state_file, &["status"], None) {
                    Ok(resp) => emit(WorkerEvent::StravaStatus {
                        configured: resp.configured.unwrap_or(false),
                        authenticated: resp.authenticated.unwrap_or(false),
                        client_id: resp.client_id.unwrap_or_default(),
                        has_secret: resp.has_secret.unwrap_or(false),
                        athlete_name: resp.athlete_name,
                        bikes: resp.bikes.unwrap_or_default(),
                        error: resp.error,
                    }),
                    Err(err) => emit(WorkerEvent::StravaStatus {
                        configured: false,
                        authenticated: false,
                        client_id: String::new(),
                        has_secret: false,
                        athlete_name: None,
                        bikes: Vec::new(),
                        error: Some(err),
                    }),
                }
            }
            WorkerCommand::SaveStravaConfig {
                client_id,
                client_secret,
            } => {
                let stdin_payload = json!({
                    "client_id": client_id,
                    "client_secret": client_secret,
                })
                .to_string();
                match run_strava_helper(
                    &strava_helper,
                    &strava_state_file,
                    &["save-config"],
                    Some(&stdin_payload),
                ) {
                    Ok(resp) => emit(WorkerEvent::StravaConfigSaved {
                        ok: resp.ok.unwrap_or(false),
                        configured: resp.configured.unwrap_or(false),
                        client_id: resp.client_id.unwrap_or_default(),
                        has_secret: resp.has_secret.unwrap_or(false),
                        error: resp.error,
                    }),
                    Err(err) => emit(WorkerEvent::StravaConfigSaved {
                        ok: false,
                        configured: false,
                        client_id: String::new(),
                        has_secret: false,
                        error: Some(err),
                    }),
                }
            }
            WorkerCommand::RefreshStravaGear => {
                let res = match run_strava_helper(
                    &strava_helper,
                    &strava_state_file,
                    &["refresh-gear"],
                    None,
                ) {
                    Ok(resp) if resp.ok.unwrap_or(false) => Ok(resp.bikes.unwrap_or_default()),
                    Ok(resp) => Err(resp
                        .error
                        .unwrap_or_else(|| "Failed to load Strava bikes".to_owned())),
                    Err(err) => Err(err),
                };
                emit(WorkerEvent::StravaGearLoaded(res));
            }
            WorkerCommand::DisconnectStrava => {
                let res = match run_strava_helper(
                    &strava_helper,
                    &strava_state_file,
                    &["disconnect"],
                    None,
                ) {
                    Ok(resp) if resp.ok.unwrap_or(false) => Ok(()),
                    Ok(resp) => Err(resp
                        .error
                        .unwrap_or_else(|| "Failed to disconnect Strava".to_owned())),
                    Err(err) => Err(err),
                };
                emit(WorkerEvent::StravaDisconnected(res));
            }
            WorkerCommand::Shutdown => break,
        }
    }
}

#[derive(Debug, Deserialize)]
struct HelperResponse {
    ok: Option<bool>,
    event: Option<String>,
    authenticated: Option<bool>,
    configured: Option<bool>,
    client_id: Option<String>,
    has_secret: Option<bool>,
    display_name: Option<String>,
    profile: Option<GarminProfile>,
    athlete_name: Option<String>,
    url: Option<String>,
    duplicate: Option<bool>,
    activity_id: Option<String>,
    activities: Option<Vec<RemoteActivity>>,
    gear: Option<Vec<GearItem>>,
    bikes: Option<Vec<GearItem>>,
    warning: Option<String>,
    error: Option<String>,
}

fn run_strava_helper(
    helper_path: &Path,
    state_file: &Path,
    extra_args: &[&str],
    stdin_line: Option<&str>,
) -> Result<HelperResponse, String> {
    let mut cmd = Command::new("python3");
    cmd.arg(helper_path).arg("--state-file").arg(state_file);
    for arg in extra_args {
        cmd.arg(arg);
    }

    let output = if let Some(payload) = stdin_line {
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("Could not launch `python3` ({e})."))?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = writeln!(stdin, "{payload}");
        }
        child
            .wait_with_output()
            .map_err(|e| format!("Strava helper failed: {e}"))?
    } else {
        cmd.output()
            .map_err(|e| format!("Could not launch `python3` ({e})."))?
    };

    let stdout = String::from_utf8_lossy(&output.stdout);
    let last_json = stdout
        .lines()
        .rev()
        .find(|line| line.trim_start().starts_with('{'));

    if let Some(line) = last_json {
        serde_json::from_str::<HelperResponse>(line)
            .map_err(|e| format!("Invalid Strava helper response: {e}"))
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        Err(if stderr.is_empty() {
            format!("Strava helper exited with status {}", output.status)
        } else {
            stderr
        })
    }
}

fn run_strava_oauth(
    helper_path: &Path,
    state_file: &Path,
    evt_tx: &Sender<WorkerEvent>,
    waker: &Waker,
) {
    let emit = |evt: WorkerEvent| {
        let _ = evt_tx.send(evt);
        waker.wake();
    };

    let mut child = match Command::new("python3")
        .arg(helper_path)
        .arg("--state-file")
        .arg(state_file)
        .arg("connect")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(c) => c,
        Err(e) => {
            emit(WorkerEvent::StravaConnectFinished {
                ok: false,
                athlete_name: None,
                bikes: Vec::new(),
                error: Some(format!("Could not launch `python3`: {e}")),
            });
            return;
        }
    };

    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill();
        emit(WorkerEvent::StravaConnectFinished {
            ok: false,
            athlete_name: None,
            bikes: Vec::new(),
            error: Some("Failed to read Strava helper stdout".to_owned()),
        });
        return;
    };

    let mut final_resp: Option<HelperResponse> = None;
    for line in BufReader::new(stdout).lines().map_while(Result::ok) {
        if !line.trim_start().starts_with('{') {
            continue;
        }
        let Ok(resp) = serde_json::from_str::<HelperResponse>(&line) else {
            continue;
        };
        if resp.event.as_deref() == Some("auth_url")
            && let Some(url) = resp.url
        {
            emit(WorkerEvent::StravaAuthUrl(url));
            continue;
        }
        final_resp = Some(resp);
    }

    let output = child.wait_with_output();
    if let Some(resp) = final_resp {
        emit(WorkerEvent::StravaConnectFinished {
            ok: resp.ok.unwrap_or(false),
            athlete_name: resp.athlete_name,
            bikes: resp.bikes.unwrap_or_default(),
            error: resp.error,
        });
    } else {
        let stderr = output
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stderr).trim().to_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Strava OAuth helper exited unexpectedly".to_owned());
        emit(WorkerEvent::StravaConnectFinished {
            ok: false,
            athlete_name: None,
            bikes: Vec::new(),
            error: Some(stderr),
        });
    }
}

fn run_simple_helper(
    garmin: &GarminRuntime,
    extra_args: &[&str],
) -> Result<HelperResponse, String> {
    let output = garmin
        .helper_command(extra_args)?
        .output()
        .map_err(|e| format!("Could not launch Garmin Connect helper: {e}"))?;

    parse_helper_output(&output)
}

fn run_helper_with_stdin(
    garmin: &GarminRuntime,
    extra_args: &[&str],
    stdin_line: &str,
) -> Result<HelperResponse, String> {
    let mut child = garmin
        .helper_command(extra_args)?
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Could not launch Garmin Connect helper: {e}"))?;

    if let Some(mut stdin) = child.stdin.take() {
        let _ = writeln!(stdin, "{stdin_line}");
        let _ = stdin.flush();
    }

    let output = child
        .wait_with_output()
        .map_err(|e| format!("Failed waiting for Garmin helper: {e}"))?;
    parse_helper_output(&output)
}

fn parse_helper_output(output: &std::process::Output) -> Result<HelperResponse, String> {
    let stdout = String::from_utf8_lossy(&output.stdout);
    let last_json = stdout
        .lines()
        .rev()
        .find(|line| line.trim_start().starts_with('{'));

    if let Some(line) = last_json {
        serde_json::from_str::<HelperResponse>(line)
            .map_err(|e| format!("Invalid helper response: {e}"))
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        Err(if stderr.is_empty() {
            format!("Helper exited with status {}", output.status)
        } else {
            stderr
        })
    }
}

fn run_interactive_login(
    garmin: &GarminRuntime,
    email: &str,
    password: &str,
    mfa_rx: &Receiver<Option<String>>,
    emit: &impl Fn(WorkerEvent),
) {
    let mut cmd = match garmin.helper_command(&["login"]) {
        Ok(c) => c,
        Err(e) => {
            emit(WorkerEvent::LoginFinished {
                ok: false,
                display_name: None,
                profile: None,
                error: Some(e),
            });
            return;
        }
    };

    let mut child = match cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(c) => c,
        Err(e) => {
            emit(WorkerEvent::LoginFinished {
                ok: false,
                display_name: None,
                profile: None,
                error: Some(format!("Could not launch Garmin Connect helper: {e}")),
            });
            return;
        }
    };

    let mut stdin = match child.stdin.take() {
        Some(s) => s,
        None => {
            let _ = child.kill();
            emit(WorkerEvent::LoginFinished {
                ok: false,
                display_name: None,
                profile: None,
                error: Some("Failed to open helper stdin".to_owned()),
            });
            return;
        }
    };

    let cred_line = json!({ "email": email, "password": password }).to_string();
    if let Err(e) = writeln!(stdin, "{cred_line}").and_then(|()| stdin.flush()) {
        let _ = child.kill();
        emit(WorkerEvent::LoginFinished {
            ok: false,
            display_name: None,
            profile: None,
            error: Some(format!("Failed to pass credentials to helper: {e}")),
        });
        return;
    }

    let stdout = match child.stdout.take() {
        Some(s) => s,
        None => {
            let _ = child.kill();
            emit(WorkerEvent::LoginFinished {
                ok: false,
                display_name: None,
                profile: None,
                error: Some("Failed to read helper stdout".to_owned()),
            });
            return;
        }
    };

    let mut final_resp: Option<HelperResponse> = None;
    for line in BufReader::new(stdout).lines().map_while(Result::ok) {
        if !line.trim_start().starts_with('{') {
            continue;
        }
        let Ok(resp) = serde_json::from_str::<HelperResponse>(&line) else {
            continue;
        };
        if resp.event.as_deref() == Some("mfa_required") {
            emit(WorkerEvent::MfaRequired);
            let reply = match mfa_rx.recv() {
                Ok(Some(code)) => json!({ "mfa_code": code }).to_string(),
                _ => json!({ "cancel": true }).to_string(),
            };
            let _ = writeln!(stdin, "{reply}").and_then(|()| stdin.flush());
            continue;
        }
        final_resp = Some(resp);
    }

    drop(stdin);
    let output = child.wait_with_output();

    if let Some(resp) = final_resp {
        emit(WorkerEvent::LoginFinished {
            ok: resp.ok.unwrap_or(false),
            display_name: resp.display_name,
            profile: resp.profile,
            error: resp.error,
        });
    } else {
        let stderr = output
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stderr).trim().to_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Garmin login helper exited unexpectedly".to_owned());
        emit(WorkerEvent::LoginFinished {
            ok: false,
            display_name: None,
            profile: None,
            error: Some(stderr),
        });
    }
}

/// Maximum timestamp difference (seconds) when matching a local `.fit` ride
/// against an existing Garmin Connect activity.
const RECONCILE_TIME_TOLERANCE_SECS: i64 = 120;

/// Matches a local `.fit` activity against activities fetched from Garmin Connect.
///
/// Requires the UTC start time to match within 2 minutes and, when distance or
/// duration is available on both sides, checks that they agree within rounding tolerances.
#[must_use]
pub fn match_remote_activity<'a>(
    local: &ActivityFile,
    remotes: &'a [RemoteActivity],
) -> Option<&'a RemoteActivity> {
    let local_ts = local.started_at?.timestamp();

    let mut best: Option<(i64, &'a RemoteActivity)> = None;
    for remote in remotes {
        let dt = (local_ts - remote.start_utc_secs).abs();
        if dt > RECONCILE_TIME_TOLERANCE_SECS {
            continue;
        }

        // Cross-check distance when both sides report non-zero distance.
        if let (Some(ld), Some(rd)) = (local.distance_m, remote.distance_m)
            && ld > 10.0
            && rd > 10.0
        {
            let diff = (ld - rd).abs();
            let max_d = ld.max(rd);
            if diff > 250.0 && (diff / max_d) > 0.05 {
                continue;
            }
        } else if let (Some(lt), Some(rt)) = (local.duration_secs, remote.duration_secs)
            && lt > 10.0
            && rt > 10.0
        {
            // Indoor / non-GPS ride: verify duration agrees reasonably.
            let diff = (lt - rt).abs();
            let max_t = lt.max(rt);
            if diff > 60.0 && (diff / max_t) > 0.05 {
                continue;
            }
        }

        match best {
            Some((best_dt, _)) if dt >= best_dt => {}
            _ => best = Some((dt, remote)),
        }
    }

    best.map(|(_, remote)| remote)
}

#[cfg(test)]
mod tests {
    use chrono::DateTime;
    use std::path::PathBuf;

    use super::*;

    fn sample_local(ts: i64, distance_m: Option<f64>, duration_secs: Option<f64>) -> ActivityFile {
        ActivityFile {
            path: PathBuf::from("/tmp/ride.fit"),
            filename: "ride.fit".into(),
            size_bytes: 1024,
            sha256: "abc".into(),
            started_at: DateTime::from_timestamp(ts, 0),
            duration_secs,
            elapsed_secs: duration_secs,
            distance_m,
            avg_speed_mps: None,
            max_speed_mps: None,
            avg_hr_bpm: None,
            ascent_m: None,
            sport: "Cycling".into(),
            parse_warning: None,
        }
    }

    #[test]
    fn matches_existing_garmin_activity_within_tolerance() {
        let local = sample_local(1_760_000_000, Some(42_150.0), Some(5_400.0));
        let remotes = vec![
            RemoteActivity {
                activity_id: Some("111".into()),
                name: "Earlier Ride".into(),
                start_utc_secs: 1_759_900_000,
                duration_secs: Some(3_600.0),
                distance_m: Some(25_000.0),
            },
            RemoteActivity {
                activity_id: Some("222".into()),
                name: "Morning Ride".into(),
                start_utc_secs: 1_760_000_008, // 8s offset
                duration_secs: Some(5_402.0),
                distance_m: Some(42_200.0), // 50m rounding diff
            },
        ];

        let matched = match_remote_activity(&local, &remotes).expect("should match");
        assert_eq!(matched.activity_id.as_deref(), Some("222"));
    }

    #[test]
    fn rejects_mismatched_distance_at_same_time() {
        let local = sample_local(1_760_000_000, Some(42_000.0), Some(5_400.0));
        let remotes = vec![RemoteActivity {
            activity_id: Some("333".into()),
            name: "Short Walk".into(),
            start_utc_secs: 1_760_000_005,
            duration_secs: Some(900.0),
            distance_m: Some(1_200.0),
        }];
        assert!(match_remote_activity(&local, &remotes).is_none());
    }

    #[test]
    fn matches_indoor_ride_without_gps_distance() {
        let local = sample_local(1_760_000_000, None, Some(2_700.0));
        let remotes = vec![RemoteActivity {
            activity_id: Some("444".into()),
            name: "Indoor Trainer".into(),
            start_utc_secs: 1_760_000_002,
            duration_secs: Some(2_705.0),
            distance_m: Some(0.0),
        }];
        let matched = match_remote_activity(&local, &remotes).expect("should match indoor");
        assert_eq!(matched.activity_id.as_deref(), Some("444"));
    }

    #[test]
    fn parses_python_versions_and_hashes_embedded_requirements() {
        assert_eq!(parse_python_version("3.12\n"), Some((3, 12)));
        assert_eq!(parse_python_version("3.14"), Some((3, 14)));
        assert_eq!(parse_python_version("invalid"), None);
        assert!(EMBEDDED_GARMIN_REQS.contains("garminconnect=="));
        assert!(EMBEDDED_GARMIN_REQS.contains("--hash=sha256:"));
        assert_eq!(sha256_hex(EMBEDDED_GARMIN_REQS.as_bytes()).len(), 64);
    }
}
