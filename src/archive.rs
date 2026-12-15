//! Local `.fit` activity backup archive and verified safe deletion from Garmin Edge devices.
//!
//! Safety invariant: EdgeSync NEVER deletes a `.fit` file from a connected device unless
//! an intact, SHA-256-verified local backup copy exists outside the device mount.

use std::collections::{BTreeSet, HashMap};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::UNIX_EPOCH;

use chrono::Datelike;
use fastframe_dirs::Dirs;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::fit::ActivityFile;

const ARCHIVE_INDEX_VERSION: u32 = 1;

#[derive(Debug, Default, Serialize, Deserialize)]
struct ArchiveIndex {
    version: u32,
    entries: HashMap<PathBuf, CachedArchiveEntry>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct CachedArchiveEntry {
    size_bytes: u64,
    mtime_secs: i64,
    mtime_nanos: u32,
    activity: ActivityFile,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileStamp {
    size_bytes: u64,
    mtime_secs: i64,
    mtime_nanos: u32,
}

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Resolves the default local backup archive directory.
///
/// Prefers `~/Documents/EdgeSync/Archive` when `$HOME/Documents` exists so users can
/// easily browse archived rides, falling back to `$XDG_STATE_HOME/edgesync/archive`.
#[must_use]
pub fn default_archive_dir(dirs: &Dirs) -> PathBuf {
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        let docs = home.join("Documents");
        if docs.is_dir() {
            return docs.join("EdgeSync").join("Archive");
        }
    }
    dirs.state.join("archive")
}

/// Computes the lowercase hex SHA-256 digest of a file on disk.
pub fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file =
        File::open(path).map_err(|e| format!("Failed to open {}: {e}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| format!("Failed to read {}: {e}", path.display()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(hex, "{b:02x}");
    }
    Ok(hex)
}

/// Verifies that `backup_path` exists on disk and its SHA-256 matches `expected_sha256`.
#[must_use]
pub fn verify_backup(backup_path: &Path, expected_sha256: &str) -> bool {
    backup_path.is_file()
        && sha256_file(backup_path)
            .map(|h| h.eq_ignore_ascii_case(expected_sha256))
            .unwrap_or(false)
}

/// Result of backing up a single `.fit` file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BackupOutcome {
    /// File was newly copied and SHA-256 verified at the returned archive path.
    Copied(PathBuf),
    /// Identical SHA-256 copy already existed at the returned archive path.
    AlreadyExists(PathBuf),
}

impl BackupOutcome {
    #[must_use]
    pub fn path(&self) -> &Path {
        match self {
            Self::Copied(p) | Self::AlreadyExists(p) => p,
        }
    }
}

/// Copies a single activity `.fit` file into `<archive_root>/<YYYY>/<filename>` atomically
/// and verifies the copied file's SHA-256 hash matches `activity.sha256`.
pub fn backup_activity(
    activity: &ActivityFile,
    archive_root: &Path,
) -> Result<BackupOutcome, String> {
    let year_folder = activity
        .started_at
        .map(|dt| dt.year().to_string())
        .unwrap_or_else(|| "unknown".to_owned());

    let dest_dir = archive_root.join(year_folder);
    fs::create_dir_all(&dest_dir).map_err(|e| {
        format!(
            "Failed to create archive folder {}: {e}",
            dest_dir.display()
        )
    })?;

    let safe_name = sanitize_archive_filename(&activity.filename);
    let primary_dest = dest_dir.join(&safe_name);

    let target_dest = if primary_dest.exists() {
        if verify_backup(&primary_dest, &activity.sha256) {
            return Ok(BackupOutcome::AlreadyExists(primary_dest));
        }
        // Filename collision with different content: disambiguate using short SHA-256 prefix.
        let short_sha: String = activity.sha256.chars().take(8).collect();
        let disambiguated = append_stem_suffix(&safe_name, &format!("-{short_sha}"));
        let alt_dest = dest_dir.join(disambiguated);
        if alt_dest.exists() && verify_backup(&alt_dest, &activity.sha256) {
            return Ok(BackupOutcome::AlreadyExists(alt_dest));
        }
        alt_dest
    } else {
        primary_dest
    };

    // Guard against copying onto itself (e.g. if user pointed Custom Device Folder at the archive).
    if same_path_or_canonical(&activity.path, &target_dest) {
        return Ok(BackupOutcome::AlreadyExists(target_dest));
    }

    // Atomic write via sibling temporary file + rename.
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_name = format!(
        ".{}.{}.{}.tmp",
        target_dest
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("activity"),
        std::process::id(),
        seq
    );
    let tmp_path = dest_dir.join(tmp_name);

    fs::copy(&activity.path, &tmp_path).map_err(|e| {
        let _ = fs::remove_file(&tmp_path);
        format!("Failed to copy {} to archive: {e}", activity.filename)
    })?;

    if !verify_backup(&tmp_path, &activity.sha256) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!(
            "SHA-256 verification failed after copying {} to archive",
            activity.filename
        ));
    }

    fs::rename(&tmp_path, &target_dest).map_err(|e| {
        let _ = fs::remove_file(&tmp_path);
        format!(
            "Failed to finalize archive file {}: {e}",
            target_dest.display()
        )
    })?;

    Ok(BackupOutcome::Copied(target_dest))
}

/// Summary returned after a batch backup operation.
#[derive(Clone, Debug, Default)]
pub struct BackupBatchReport {
    /// `(sha256, filename, archive_path)` for every activity that succeeded (new or already present).
    pub archived: Vec<(String, String, PathBuf)>,
    pub newly_copied: usize,
    pub already_present: usize,
    pub failures: Vec<(String, String)>,
}

/// Backs up a batch of activities to `archive_root`.
#[must_use]
pub fn backup_activities_batch(
    activities: &[ActivityFile],
    archive_root: &Path,
) -> BackupBatchReport {
    let mut report = BackupBatchReport::default();
    for activity in activities {
        match backup_activity(activity, archive_root) {
            Ok(BackupOutcome::Copied(path)) => {
                report.newly_copied += 1;
                report
                    .archived
                    .push((activity.sha256.clone(), activity.filename.clone(), path));
            }
            Ok(BackupOutcome::AlreadyExists(path)) => {
                report.already_present += 1;
                report
                    .archived
                    .push((activity.sha256.clone(), activity.filename.clone(), path));
            }
            Err(err) => {
                report.failures.push((activity.filename.clone(), err));
            }
        }
    }
    report
}

/// Summary returned after safely deleting activities from a connected Garmin Edge.
#[derive(Clone, Debug, Default)]
pub struct DeleteBatchReport {
    /// SHA-256 digests successfully removed from the device.
    pub deleted_shas: Vec<String>,
    /// Any newly created or verified backups `(sha256, filename, backup_path)` to record in ledger.
    pub verified_backups: Vec<(String, String, PathBuf)>,
    pub freed_bytes: u64,
    pub failures: Vec<(String, String)>,
}

/// Safely deletes `.fit` files from the connected device after verifying (and optionally creating)
/// an intact SHA-256-verified copy in `archive_root`.
///
/// Refuses to delete any file whose verified local backup cannot be confirmed on disk, or any
/// file residing inside `archive_root` itself.
#[must_use]
pub fn safe_delete_activities(
    targets: &[(ActivityFile, Option<PathBuf>)],
    archive_root: &Path,
    backup_first: bool,
) -> DeleteBatchReport {
    let mut report = DeleteBatchReport::default();
    let canonical_archive = fs::canonicalize(archive_root).ok();

    for (activity, existing_backup) in targets {
        // Never allow deleting a file inside the local archive itself.
        if let (Some(arch), Ok(src_canon)) = (&canonical_archive, fs::canonicalize(&activity.path))
            && src_canon.starts_with(arch)
        {
            report.failures.push((
                activity.filename.clone(),
                "Refused to delete a file located inside the local backup archive.".to_owned(),
            ));
            continue;
        }

        // 1. Ensure an intact, SHA-256-verified backup exists on disk.
        let verified_path = if let Some(existing) = existing_backup
            && verify_backup(existing, &activity.sha256)
            && !same_path_or_canonical(&activity.path, existing)
        {
            existing.clone()
        } else if backup_first {
            match backup_activity(activity, archive_root) {
                Ok(outcome) => {
                    let path = outcome.path().to_path_buf();
                    if same_path_or_canonical(&activity.path, &path) {
                        report.failures.push((
                            activity.filename.clone(),
                            "Refused to delete: source file is the archive copy itself.".to_owned(),
                        ));
                        continue;
                    }
                    path
                }
                Err(err) => {
                    report.failures.push((
                        activity.filename.clone(),
                        format!("Backup failed (file kept on device): {err}"),
                    ));
                    continue;
                }
            }
        } else {
            report.failures.push((
                activity.filename.clone(),
                "No verified local backup found (file kept on device).".to_owned(),
            ));
            continue;
        };

        // 2. Final SHA-256 check on the backup immediately before removal.
        if !verify_backup(&verified_path, &activity.sha256) {
            report.failures.push((
                activity.filename.clone(),
                "Local backup integrity check failed (file kept on device).".to_owned(),
            ));
            continue;
        }

        report.verified_backups.push((
            activity.sha256.clone(),
            activity.filename.clone(),
            verified_path,
        ));

        // 3. Remove from device.
        match fs::remove_file(&activity.path) {
            Ok(()) => {
                report.deleted_shas.push(activity.sha256.clone());
                report.freed_bytes += activity.size_bytes;
            }
            Err(err) => {
                report.failures.push((
                    activity.filename.clone(),
                    format!("Could not remove from device: {err}"),
                ));
            }
        }
    }

    report
}

/// Scans the local backup archive (`archive_root` and immediate year subdirectories)
/// for `.fit` files, returning parsed activities sorted newest-first and deduplicated
/// by SHA-256. Skips temporary `.tmp` files and symlinks.
#[cfg(test)]
#[must_use]
pub fn scan_archive_activities(archive_root: &Path) -> Vec<ActivityFile> {
    scan_archive_activities_cached(archive_root, None)
}

/// Same as [`scan_archive_activities`], accelerated by:
/// 1. An on-disk `(size, mtime)` metadata index (`cache_file`) so unchanged `.fit` files
///    skip file I/O, SHA-256 hashing, and FIT decoding completely.
/// 2. Multi-core scoped parallel parsing for uncached/newly added `.fit` files.
#[must_use]
pub fn scan_archive_activities_cached(
    archive_root: &Path,
    cache_file: Option<&Path>,
) -> Vec<ActivityFile> {
    if !archive_root.is_dir() {
        return Vec::new();
    }

    let mut dirs_to_scan = vec![archive_root.to_path_buf()];
    if let Ok(entries) = fs::read_dir(archive_root) {
        for entry in entries.flatten() {
            let path = entry.path();
            if let Ok(ft) = entry.file_type()
                && ft.is_dir()
                && !ft.is_symlink()
            {
                dirs_to_scan.push(path);
            }
        }
    }

    let mut candidates: Vec<(PathBuf, Option<FileStamp>)> = Vec::new();
    for dir in dirs_to_scan {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if !ft.is_file() || ft.is_symlink() {
                continue;
            }
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if name.starts_with('.') {
                continue;
            }
            let is_fit = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("fit"));
            if is_fit {
                let stamp = entry.metadata().ok().and_then(file_stamp_from_meta);
                candidates.push((path, stamp));
            }
        }
    }
    candidates.sort_by(|a, b| a.0.cmp(&b.0));

    let cached_entries = cache_file.and_then(load_archive_index).unwrap_or_default();

    let mut resolved: Vec<Option<ActivityFile>> = vec![None; candidates.len()];
    let mut misses: Vec<(usize, PathBuf, Option<FileStamp>)> = Vec::new();
    let mut next_entries: HashMap<PathBuf, CachedArchiveEntry> =
        HashMap::with_capacity(candidates.len());
    let mut cache_dirty = false;

    for (idx, (path, stamp)) in candidates.into_iter().enumerate() {
        if let Some(st) = stamp
            && let Some(cached) = cached_entries.get(&path)
            && cached.size_bytes == st.size_bytes
            && cached.mtime_secs == st.mtime_secs
            && cached.mtime_nanos == st.mtime_nanos
            && cached.activity.path == path
        {
            resolved[idx] = Some(cached.activity.clone());
            next_entries.insert(path, cached.clone());
        } else {
            misses.push((idx, path, stamp));
        }
    }

    if !misses.is_empty() {
        cache_dirty = true;
        let parsed_misses = parse_fit_batch_parallel(&misses);
        for (idx, path, stamp, activity) in parsed_misses {
            if let Some(st) = stamp {
                next_entries.insert(
                    path,
                    CachedArchiveEntry {
                        size_bytes: st.size_bytes,
                        mtime_secs: st.mtime_secs,
                        mtime_nanos: st.mtime_nanos,
                        activity: activity.clone(),
                    },
                );
            }
            resolved[idx] = Some(activity);
        }
    }

    if next_entries.len() != cached_entries.len() {
        cache_dirty = true;
    }

    if cache_dirty && let Some(path) = cache_file {
        save_archive_index(path, next_entries);
    }

    let mut seen_shas = BTreeSet::new();
    let mut activities = Vec::with_capacity(resolved.len());
    for activity in resolved.into_iter().flatten() {
        if seen_shas.insert(activity.sha256.clone()) {
            activities.push(activity);
        }
    }

    activities.sort_by(|a, b| {
        b.started_at
            .cmp(&a.started_at)
            .then_with(|| b.filename.cmp(&a.filename))
    });
    activities
}

fn file_stamp_from_meta(meta: fs::Metadata) -> Option<FileStamp> {
    let modified = meta.modified().ok()?;
    let (mtime_secs, mtime_nanos) = match modified.duration_since(UNIX_EPOCH) {
        Ok(dur) => (i64::try_from(dur.as_secs()).ok()?, dur.subsec_nanos()),
        Err(err) => {
            let dur = err.duration();
            (-i64::try_from(dur.as_secs()).ok()?, dur.subsec_nanos())
        }
    };
    Some(FileStamp {
        size_bytes: meta.len(),
        mtime_secs,
        mtime_nanos,
    })
}

fn parse_fit_batch_parallel(
    misses: &[(usize, PathBuf, Option<FileStamp>)],
) -> Vec<(usize, PathBuf, Option<FileStamp>, ActivityFile)> {
    if misses.len() <= 1 {
        return misses
            .iter()
            .filter_map(|(idx, path, stamp)| {
                crate::fit::parse_fit_file(path)
                    .ok()
                    .map(|act| (*idx, path.clone(), *stamp, act))
            })
            .collect();
    }

    let worker_count = std::thread::available_parallelism()
        .map(std::num::NonZeroUsize::get)
        .unwrap_or(4)
        .clamp(2, 8)
        .min(misses.len());
    let next_idx = AtomicUsize::new(0);

    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(worker_count);
        for _ in 0..worker_count {
            let next_ref = &next_idx;
            handles.push(scope.spawn(move || {
                let mut local = Vec::new();
                loop {
                    let i = next_ref.fetch_add(1, Ordering::Relaxed);
                    let Some((orig_idx, path, stamp)) = misses.get(i) else {
                        break;
                    };
                    if let Ok(act) = crate::fit::parse_fit_file(path) {
                        local.push((*orig_idx, path.clone(), *stamp, act));
                    }
                }
                local
            }));
        }

        let mut combined = Vec::with_capacity(misses.len());
        for handle in handles {
            if let Ok(chunk) = handle.join() {
                combined.extend(chunk);
            }
        }
        combined
    })
}

fn load_archive_index(path: &Path) -> Option<HashMap<PathBuf, CachedArchiveEntry>> {
    let raw = fs::read_to_string(path).ok()?;
    let parsed: ArchiveIndex = serde_json::from_str(&raw).ok()?;
    if parsed.version != ARCHIVE_INDEX_VERSION {
        return None;
    }
    Some(parsed.entries)
}

fn save_archive_index(path: &Path, entries: HashMap<PathBuf, CachedArchiveEntry>) {
    let Some(parent) = path.parent() else {
        return;
    };
    if fs::create_dir_all(parent).is_err() {
        return;
    }
    let index = ArchiveIndex {
        version: ARCHIVE_INDEX_VERSION,
        entries,
    };
    let Ok(bytes) = serde_json::to_vec(&index) else {
        return;
    };
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp = parent.join(format!(".archive_index.{}.{}.tmp", std::process::id(), seq));
    if fs::write(&tmp, &bytes).is_err() {
        let _ = fs::remove_file(&tmp);
        return;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    }
    if fs::rename(&tmp, path).is_err() {
        let _ = fs::remove_file(&tmp);
    }
}

fn sanitize_archive_filename(raw: &str) -> String {
    let base = Path::new(raw)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("activity.fit");
    let cleaned: String = base
        .chars()
        .map(|c| match c {
            '/' | '\\' | '\0' => '_',
            _ => c,
        })
        .collect();
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        "activity.fit".to_owned()
    } else {
        cleaned
    }
}

fn append_stem_suffix(filename: &str, suffix: &str) -> String {
    let path = Path::new(filename);
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("activity");
    match path.extension().and_then(|e| e.to_str()) {
        Some(ext) if !ext.is_empty() => format!("{stem}{suffix}.{ext}"),
        _ => format!("{stem}{suffix}"),
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn make_activity(path: &Path, content: &[u8], year: i32) -> ActivityFile {
        fs::write(path, content).expect("write fit");
        let sha256 = sha256_file(path).expect("sha256");
        ActivityFile {
            path: path.to_path_buf(),
            filename: path.file_name().unwrap().to_string_lossy().into_owned(),
            size_bytes: content.len() as u64,
            sha256,
            started_at: Some(chrono::Utc.with_ymd_and_hms(year, 6, 15, 8, 0, 0).unwrap()),
            duration_secs: Some(3600.0),
            elapsed_secs: Some(3900.0),
            distance_m: Some(30_000.0),
            avg_speed_mps: Some(8.33),
            max_speed_mps: Some(13.5),
            avg_hr_bpm: Some(145),
            ascent_m: Some(320.0),
            sport: "Cycling".into(),
            parse_warning: None,
        }
    }

    #[test]
    fn backs_up_into_year_folder_idempotently_and_handles_collisions() {
        let dev_dir = tempfile::tempdir().expect("dev tempdir");
        let arch_dir = tempfile::tempdir().expect("arch tempdir");

        let src1 = dev_dir.path().join("2026-06-15-08-00-00.fit");
        let act1 = make_activity(&src1, b"FIT-PAYLOAD-ONE", 2026);

        let first = backup_activity(&act1, arch_dir.path()).expect("backup 1");
        assert_eq!(
            first,
            BackupOutcome::Copied(arch_dir.path().join("2026/2026-06-15-08-00-00.fit"))
        );

        // Second backup of identical file is idempotent.
        let second = backup_activity(&act1, arch_dir.path()).expect("backup 2");
        assert_eq!(
            second,
            BackupOutcome::AlreadyExists(arch_dir.path().join("2026/2026-06-15-08-00-00.fit"))
        );

        // Different content with the same filename gets disambiguated instead of overwriting.
        let act2 = make_activity(&src1, b"FIT-PAYLOAD-DIFFERENT", 2026);
        let third = backup_activity(&act2, arch_dir.path()).expect("backup 3");
        let expected_alt = arch_dir.path().join(format!(
            "2026/2026-06-15-08-00-00-{}.fit",
            &act2.sha256[..8]
        ));
        assert_eq!(third, BackupOutcome::Copied(expected_alt.clone()));
        assert!(verify_backup(first.path(), &act1.sha256));
        assert!(verify_backup(&expected_alt, &act2.sha256));
    }

    #[test]
    fn safe_delete_refuses_without_verified_backup_and_deletes_once_backed_up() {
        let dev_dir = tempfile::tempdir().expect("dev tempdir");
        let arch_dir = tempfile::tempdir().expect("arch tempdir");

        let src = dev_dir.path().join("ride.fit");
        let act = make_activity(&src, b"IMPORTANT-RIDE-DATA", 2026);

        // Without backup_first and without an existing backup, delete MUST refuse.
        let refused = safe_delete_activities(&[(act.clone(), None)], arch_dir.path(), false);
        assert!(refused.deleted_shas.is_empty());
        assert_eq!(refused.failures.len(), 1);
        assert!(
            src.exists(),
            "device file must not be deleted without backup"
        );

        // With corrupted backup and backup_first=false, delete MUST still refuse.
        let bad_backup = arch_dir.path().join("corrupt.fit");
        fs::write(&bad_backup, b"CORRUPTED").expect("write corrupt");
        let refused_corrupt =
            safe_delete_activities(&[(act.clone(), Some(bad_backup))], arch_dir.path(), false);
        assert!(refused_corrupt.deleted_shas.is_empty());
        assert!(
            src.exists(),
            "device file must not be deleted with corrupt backup"
        );

        // With backup_first=true, EdgeSync backs up, verifies SHA-256, then deletes from device.
        let ok = safe_delete_activities(&[(act.clone(), None)], arch_dir.path(), true);
        assert_eq!(ok.deleted_shas, vec![act.sha256.clone()]);
        assert_eq!(ok.freed_bytes, act.size_bytes);
        assert!(ok.failures.is_empty());
        assert!(
            !src.exists(),
            "device file should be deleted after verified backup"
        );
        assert_eq!(ok.verified_backups.len(), 1);
        assert!(verify_backup(&ok.verified_backups[0].2, &act.sha256));
    }

    #[test]
    fn safe_delete_refuses_if_source_is_inside_archive() {
        let arch_dir = tempfile::tempdir().expect("arch tempdir");
        let year_dir = arch_dir.path().join("2026");
        fs::create_dir_all(&year_dir).expect("mkdir");
        let inside = year_dir.join("archived.fit");
        let act = make_activity(&inside, b"ARCHIVED-RIDE", 2026);

        let report = safe_delete_activities(
            &[(act.clone(), Some(inside.clone()))],
            arch_dir.path(),
            true,
        );
        assert!(report.deleted_shas.is_empty());
        assert_eq!(report.failures.len(), 1);
        assert!(inside.exists(), "archive copy must never be deleted");
    }

    #[test]
    fn scans_local_archive_year_folders_and_deduplicates() {
        let arch_dir = tempfile::tempdir().expect("arch tempdir");
        let y2026 = arch_dir.path().join("2026");
        let y2025 = arch_dir.path().join("2025");
        fs::create_dir_all(&y2026).expect("mkdir 2026");
        fs::create_dir_all(&y2025).expect("mkdir 2025");
        fs::write(y2026.join("2026-06-15-08-00-00.fit"), b"FIT-2026").expect("write");
        fs::write(y2025.join("2025-11-02-09-00-00.fit"), b"FIT-2025").expect("write");
        // Duplicate content + hidden temp file + non-fit file should all be ignored.
        fs::write(y2026.join("dup.fit"), b"FIT-2026").expect("write dup");
        fs::write(y2026.join(".partial.fit"), b"TMP").expect("write tmp");
        fs::write(y2026.join("notes.txt"), b"txt").expect("write txt");

        let found = scan_archive_activities(arch_dir.path());
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].filename, "2026-06-15-08-00-00.fit");
        assert_eq!(found[1].filename, "2025-11-02-09-00-00.fit");
    }

    #[test]
    fn cached_archive_scan_reuses_index_and_invalidates_on_change() {
        let arch_dir = tempfile::tempdir().expect("arch tempdir");
        let cache_dir = tempfile::tempdir().expect("cache tempdir");
        let cache_file = cache_dir.path().join("archive_index.json");

        let y2026 = arch_dir.path().join("2026");
        fs::create_dir_all(&y2026).expect("mkdir");
        let ride_a = y2026.join("2026-06-15-08-00-00.fit");
        let ride_b = y2026.join("2026-06-16-09-00-00.fit");
        fs::write(&ride_a, b"RIDE-A").expect("write a");
        fs::write(&ride_b, b"RIDE-B").expect("write b");

        let first = scan_archive_activities_cached(arch_dir.path(), Some(&cache_file));
        assert_eq!(first.len(), 2);
        assert!(cache_file.exists());

        // Second scan hits cache and returns identical results.
        let second = scan_archive_activities_cached(arch_dir.path(), Some(&cache_file));
        assert_eq!(second, first);

        // Modifying a file (different size) invalidates only that entry.
        fs::write(&ride_b, b"RIDE-B-UPDATED-CONTENT").expect("rewrite b");
        let third = scan_archive_activities_cached(arch_dir.path(), Some(&cache_file));
        assert_eq!(third.len(), 2);
        assert_ne!(
            third
                .iter()
                .find(|a| a.path == ride_b)
                .map(|a| a.sha256.as_str()),
            first
                .iter()
                .find(|a| a.path == ride_b)
                .map(|a| a.sha256.as_str())
        );

        // Deleting a file prunes it from both the result and the index.
        fs::remove_file(&ride_a).expect("remove a");
        let fourth = scan_archive_activities_cached(arch_dir.path(), Some(&cache_file));
        assert_eq!(fourth.len(), 1);
        assert_eq!(fourth[0].path, ride_b);
    }
}
