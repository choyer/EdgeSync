//! Pure-Rust `.fit` metadata extraction and ride formatting helpers.

use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Local, NaiveDateTime, TimeZone, Utc};
use fitparser::Value;
use fitparser::profile::MesgNum;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Metadata extracted from a single `.fit` file on the Garmin Edge 500.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ActivityFile {
    pub path: PathBuf,
    pub filename: String,
    pub size_bytes: u64,
    pub sha256: String,
    pub started_at: Option<DateTime<Utc>>,
    pub duration_secs: Option<f64>,
    pub elapsed_secs: Option<f64>,
    pub distance_m: Option<f64>,
    pub avg_speed_mps: Option<f64>,
    pub max_speed_mps: Option<f64>,
    pub avg_hr_bpm: Option<u16>,
    pub ascent_m: Option<f64>,
    pub sport: String,
    pub parse_warning: Option<String>,
}

/// Parses a `.fit` file, computing its SHA-256 hash and extracting session metrics.
///
/// If FIT decoding fails (e.g. a slightly truncated file), returns a best-effort
/// `ActivityFile` using filename timestamp metadata and sets `parse_warning`.
pub fn parse_fit_file(path: &Path) -> std::io::Result<ActivityFile> {
    let filename = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "unknown.fit".to_owned());

    let mut file = File::open(path)?;
    let metadata = file.metadata()?;
    let size_bytes = metadata.len();

    let mut bytes = Vec::with_capacity(size_bytes as usize);
    file.read_to_end(&mut bytes)?;

    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    let sha256 = hex_encode(&hasher.finalize());

    let mut activity = ActivityFile {
        path: path.to_path_buf(),
        filename: filename.clone(),
        size_bytes,
        sha256,
        started_at: parse_filename_timestamp(&filename),
        duration_secs: None,
        elapsed_secs: None,
        distance_m: None,
        avg_speed_mps: None,
        max_speed_mps: None,
        avg_hr_bpm: None,
        ascent_m: None,
        sport: "Cycling".to_owned(),
        parse_warning: None,
    };

    let parse_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut reader = BufReader::new(bytes.as_slice());
        fitparser::from_reader(&mut reader)
    }));

    match parse_result {
        Ok(Ok(records)) => {
            extract_metrics(&records, &mut activity);
        }
        Ok(Err(err)) => {
            activity.parse_warning = Some(format!("FIT metadata incomplete: {err}"));
        }
        Err(_) => {
            activity.parse_warning =
                Some("FIT parser panicked on this file; upload still supported.".to_owned());
        }
    }

    if activity.started_at.is_none()
        && let Ok(modified) = metadata.modified()
    {
        activity.started_at = Some(DateTime::<Utc>::from(modified));
    }

    if activity.avg_speed_mps.is_none()
        && let (Some(dist), Some(dur)) = (activity.distance_m, activity.duration_secs)
        && dur > 0.0
    {
        activity.avg_speed_mps = Some(dist / dur);
    }

    Ok(activity)
}

fn extract_metrics(records: &[fitparser::FitDataRecord], activity: &mut ActivityFile) {
    let mut total_timer = 0.0f64;
    let mut total_elapsed = 0.0f64;
    let mut total_distance = 0.0f64;
    let mut total_ascent = 0.0f64;
    let mut max_speed = 0.0f64;
    let mut has_session = false;

    for record in records {
        match record.kind() {
            MesgNum::Session => {
                has_session = true;
                for field in record.fields() {
                    match field.name() {
                        "start_time" => {
                            if let Value::Timestamp(ts) = field.value() {
                                // Prefer FIT's authoritative UTC start_time over filename guess.
                                activity.started_at = Some(ts.with_timezone(&Utc));
                            }
                        }
                        "total_timer_time" => {
                            if let Some(v) = value_as_f64(field.value()) {
                                total_timer += v;
                            }
                        }
                        "total_elapsed_time" => {
                            if let Some(v) = value_as_f64(field.value()) {
                                total_elapsed += v;
                            }
                        }
                        "total_distance" => {
                            if let Some(v) = value_as_f64(field.value()) {
                                total_distance += v;
                            }
                        }
                        "enhanced_avg_speed" | "avg_speed" => {
                            if let Some(v) = value_as_f64(field.value())
                                && v > 0.0
                            {
                                activity.avg_speed_mps = Some(v);
                            }
                        }
                        "enhanced_max_speed" | "max_speed" => {
                            if let Some(v) = value_as_f64(field.value())
                                && v > max_speed
                            {
                                max_speed = v;
                            }
                        }
                        "avg_heart_rate" => {
                            if let Some(v) = value_as_f64(field.value())
                                && v > 0.0
                            {
                                activity.avg_hr_bpm = Some(v.round() as u16);
                            }
                        }
                        "total_ascent" => {
                            if let Some(v) = value_as_f64(field.value()) {
                                total_ascent += v;
                            }
                        }
                        "sport" => {
                            if let Value::String(s) = field.value() {
                                activity.sport = title_case_sport(s);
                            }
                        }
                        _ => {}
                    }
                }
            }
            MesgNum::FileId | MesgNum::Activity if !has_session => {
                for field in record.fields() {
                    if (field.name() == "time_created" || field.name() == "timestamp")
                        && let Value::Timestamp(ts) = field.value()
                        && activity.started_at.is_none()
                    {
                        activity.started_at = Some(ts.with_timezone(&Utc));
                    }
                }
            }
            _ => {}
        }
    }

    if total_timer > 0.0 {
        activity.duration_secs = Some(total_timer);
    } else if total_elapsed > 0.0 {
        activity.duration_secs = Some(total_elapsed);
    }

    if total_elapsed > 0.0 {
        activity.elapsed_secs = Some(total_elapsed);
    } else if total_timer > 0.0 {
        activity.elapsed_secs = Some(total_timer);
    }

    if max_speed > 0.0 {
        activity.max_speed_mps = Some(max_speed);
    }

    if total_distance > 0.0 {
        activity.distance_m = Some(total_distance);
    }

    if total_ascent > 0.0 {
        activity.ascent_m = Some(total_ascent);
    }
}

fn value_as_f64(val: &Value) -> Option<f64> {
    match val {
        Value::Float32(v) => Some(f64::from(*v)),
        Value::Float64(v) => Some(*v),
        Value::UInt8(v) | Value::UInt8z(v) => Some(f64::from(*v)),
        Value::UInt16(v) | Value::UInt16z(v) => Some(f64::from(*v)),
        Value::UInt32(v) | Value::UInt32z(v) => Some(f64::from(*v)),
        Value::UInt64(v) | Value::UInt64z(v) => Some(*v as f64),
        Value::SInt8(v) => Some(f64::from(*v)),
        Value::SInt16(v) => Some(f64::from(*v)),
        Value::SInt32(v) => Some(f64::from(*v)),
        Value::SInt64(v) => Some(*v as f64),
        _ => None,
    }
}

fn title_case_sport(raw: &str) -> String {
    let cleaned = raw.replace('_', " ");
    let mut chars = cleaned.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => "Cycling".to_owned(),
    }
}

/// Parses Edge 500 timestamp filenames like `2026-10-14-08-30-15.fit` as local time.
#[must_use]
pub fn parse_filename_timestamp(filename: &str) -> Option<DateTime<Utc>> {
    let stem = Path::new(filename).file_stem()?.to_str()?;
    let naive = NaiveDateTime::parse_from_str(stem, "%Y-%m-%d-%H-%M-%S").ok()?;
    Local
        .from_local_datetime(&naive)
        .single()
        .map(|dt| dt.with_timezone(&Utc))
        .or_else(|| Some(Utc.from_utc_datetime(&naive)))
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

/// Formats a UTC timestamp in the user's local timezone.
#[must_use]
pub fn format_date(dt: Option<DateTime<Utc>>) -> String {
    match dt {
        Some(ts) => ts
            .with_timezone(&Local)
            .format("%Y-%m-%d  %H:%M")
            .to_string(),
        None => "—".to_owned(),
    }
}

/// Formats a UTC timestamp in a readable full date/time string for detail views.
#[must_use]
pub fn format_date_long(dt: Option<DateTime<Utc>>) -> String {
    match dt {
        Some(ts) => ts
            .with_timezone(&Local)
            .format("%a, %b %d, %Y · %H:%M")
            .to_string(),
        None => "—".to_owned(),
    }
}

/// Formats a duration in seconds as `H:MM:SS` or `MM:SS`.
#[must_use]
pub fn format_duration(secs: Option<f64>) -> String {
    let Some(s) = secs else {
        return "—".to_owned();
    };
    let total = s.round().max(0.0) as u64;
    let hours = total / 3600;
    let mins = (total % 3600) / 60;
    let rem = total % 60;
    if hours > 0 {
        format!("{hours}h {mins:02}m")
    } else {
        format!("{mins}m {rem:02}s")
    }
}

/// Formats distance in meters as km or miles.
#[must_use]
pub fn format_distance(meters: Option<f64>, imperial: bool) -> String {
    let Some(m) = meters else {
        return "—".to_owned();
    };
    if imperial {
        format!("{:.1} mi", m / 1609.344)
    } else {
        format!("{:.1} km", m / 1000.0)
    }
}

/// Formats speed in m/s as km/h or mph.
#[must_use]
pub fn format_speed(mps: Option<f64>, imperial: bool) -> String {
    let Some(v) = mps else {
        return "—".to_owned();
    };
    if imperial {
        format!("{:.1} mph", v * 2.236_936)
    } else {
        format!("{:.1} km/h", v * 3.6)
    }
}

/// Formats elevation gain in meters or feet.
#[must_use]
pub fn format_ascent(meters: Option<f64>, imperial: bool) -> String {
    let Some(m) = meters else {
        return "—".to_owned();
    };
    if imperial {
        format!("{:.0} ft", m * 3.280_84)
    } else {
        format!("{:.0} m", m)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_edge_500_filename_timestamp() {
        let parsed = parse_filename_timestamp("2026-06-15-07-45-30.fit");
        assert!(parsed.is_some());
        assert!(parse_filename_timestamp("not-a-date.fit").is_none());
    }

    #[test]
    fn formats_metrics_metric_and_imperial() {
        assert_eq!(format_distance(Some(42_500.0), false), "42.5 km");
        assert_eq!(format_distance(Some(16_093.44), true), "10.0 mi");
        assert_eq!(format_duration(Some(5430.0)), "1h 30m");
        assert_eq!(format_duration(Some(754.0)), "12m 34s");
        assert_eq!(format_speed(Some(10.0), false), "36.0 km/h");
        assert_eq!(format_ascent(Some(100.0), false), "100 m");
    }

    #[test]
    fn handles_invalid_fit_gracefully() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("2026-05-01-09-00-00.fit");
        std::fs::write(&path, b"not actually a fit file").expect("write");

        let parsed = parse_fit_file(&path).expect("parse");
        assert_eq!(parsed.filename, "2026-05-01-09-00-00.fit");
        assert_eq!(parsed.sha256.len(), 64);
        assert!(parsed.started_at.is_some());
        assert!(parsed.parse_warning.is_some());
    }
}
