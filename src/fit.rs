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

const SEMICIRCLES_TO_DEGREES: f64 = 180.0 / 2_147_483_648.0;

/// One time-series sample extracted from a FIT `record` message.
#[derive(Clone, Debug, PartialEq)]
pub struct TrackPoint {
    pub timestamp: Option<DateTime<Utc>>,
    pub elapsed_secs: f64,
    pub distance_m: Option<f64>,
    pub lat_deg: Option<f64>,
    pub lon_deg: Option<f64>,
    pub altitude_m: Option<f64>,
    pub speed_mps: Option<f64>,
    pub hr_bpm: Option<u16>,
    pub cadence_rpm: Option<u16>,
    pub power_w: Option<u16>,
}

/// One lap split extracted from a FIT `lap` message.
#[derive(Clone, Debug, PartialEq)]
pub struct LapSplit {
    pub index: usize,
    pub distance_m: Option<f64>,
    pub duration_secs: Option<f64>,
    pub avg_speed_mps: Option<f64>,
    pub avg_hr_bpm: Option<u16>,
    pub ascent_m: Option<f64>,
    pub avg_power_w: Option<u16>,
    pub avg_cadence_rpm: Option<u16>,
}

/// Additional cycling/fitness sensor summary metrics from FIT `session` / `record` messages.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SensorSummary {
    pub max_hr_bpm: Option<u16>,
    pub avg_cadence_rpm: Option<u16>,
    pub max_cadence_rpm: Option<u16>,
    pub avg_power_w: Option<u16>,
    pub normalized_power_w: Option<u16>,
    pub calories_kcal: Option<u32>,
}

impl SensorSummary {
    #[must_use]
    pub fn has_any(&self) -> bool {
        self.max_hr_bpm.is_some()
            || self.avg_cadence_rpm.is_some()
            || self.avg_power_w.is_some()
            || self.normalized_power_w.is_some()
            || self.calories_kcal.is_some()
    }
}

/// Full parsed telemetry for a single inspected activity (lazy-loaded on demand).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ActivityTelemetry {
    /// Downsampled points (<= 500) for silky 60fps route & chart rendering.
    pub points: Vec<TrackPoint>,
    /// Total number of raw GPS points in the `.fit` file.
    pub raw_gps_count: usize,
    /// Bounding box of valid GPS points: `(min_lat, max_lat, min_lon, max_lon)`.
    pub gps_bounds: Option<(f64, f64, f64, f64)>,
    pub sensors: SensorSummary,
    pub laps: Vec<LapSplit>,
    pub has_elevation: bool,
    pub has_speed: bool,
    pub has_hr: bool,
    pub has_cadence: bool,
    pub has_power: bool,
}

impl ActivityTelemetry {
    #[must_use]
    pub fn has_gps(&self) -> bool {
        self.raw_gps_count >= 2 && self.gps_bounds.is_some()
    }
}

fn semicircles_to_degrees(raw: f64) -> Option<f64> {
    if !raw.is_finite() {
        return None;
    }
    // FIT uses 0x7FFF_FFFF (2_147_483_647) as sentinel for invalid sint32 coordinates.
    if raw.abs() >= 2_147_483_646.0 {
        return None;
    }
    Some(raw * SEMICIRCLES_TO_DEGREES)
}

fn valid_gps_pair(lat: Option<f64>, lon: Option<f64>) -> Option<(f64, f64)> {
    let (lat, lon) = (lat?, lon?);
    if !lat.is_finite() || !lon.is_finite() {
        return None;
    }
    if lat.abs() > 90.0 || lon.abs() > 180.0 {
        return None;
    }
    // Filter out null-island (0, 0) uninitialized GPS fixes.
    if lat.abs() < 1e-5 && lon.abs() < 1e-5 {
        return None;
    }
    Some((lat, lon))
}

fn parse_raw_records_and_telemetry(
    path: &Path,
) -> Result<(Vec<TrackPoint>, SensorSummary, Vec<LapSplit>), String> {
    let bytes = std::fs::read(path).map_err(|e| format!("Failed to read FIT file: {e}"))?;
    let parse_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut reader = BufReader::new(bytes.as_slice());
        fitparser::from_reader(&mut reader)
    }));
    let records = match parse_result {
        Ok(Ok(recs)) => recs,
        Ok(Err(err)) => return Err(format!("FIT parse error: {err}")),
        Err(_) => return Err("FIT parser panicked while reading trackpoints.".to_owned()),
    };

    let mut raw_points: Vec<TrackPoint> = Vec::new();
    let mut sensors = SensorSummary::default();
    let mut laps: Vec<LapSplit> = Vec::new();
    let mut first_ts: Option<DateTime<Utc>> = None;
    let mut total_calories = 0u32;

    for record in &records {
        match record.kind() {
            MesgNum::Session => {
                for field in record.fields() {
                    match field.name() {
                        "max_heart_rate" => {
                            if let Some(v) = value_as_f64(field.value())
                                && v > 0.0
                            {
                                let bpm = v.round() as u16;
                                sensors.max_hr_bpm =
                                    Some(sensors.max_hr_bpm.map_or(bpm, |cur| cur.max(bpm)));
                            }
                        }
                        "avg_cadence" => {
                            if let Some(v) = value_as_f64(field.value())
                                && v > 0.0
                            {
                                sensors.avg_cadence_rpm = Some(v.round() as u16);
                            }
                        }
                        "max_cadence" => {
                            if let Some(v) = value_as_f64(field.value())
                                && v > 0.0
                            {
                                let rpm = v.round() as u16;
                                sensors.max_cadence_rpm =
                                    Some(sensors.max_cadence_rpm.map_or(rpm, |cur| cur.max(rpm)));
                            }
                        }
                        "avg_power" => {
                            if let Some(v) = value_as_f64(field.value())
                                && v > 0.0
                            {
                                sensors.avg_power_w = Some(v.round() as u16);
                            }
                        }
                        "normalized_power" => {
                            if let Some(v) = value_as_f64(field.value())
                                && v > 0.0
                            {
                                sensors.normalized_power_w = Some(v.round() as u16);
                            }
                        }
                        "total_calories" => {
                            if let Some(v) = value_as_f64(field.value())
                                && v > 0.0
                            {
                                total_calories = total_calories.saturating_add(v.round() as u32);
                            }
                        }
                        _ => {}
                    }
                }
            }
            MesgNum::Lap => {
                let mut lap = LapSplit {
                    index: laps.len() + 1,
                    distance_m: None,
                    duration_secs: None,
                    avg_speed_mps: None,
                    avg_hr_bpm: None,
                    ascent_m: None,
                    avg_power_w: None,
                    avg_cadence_rpm: None,
                };
                let mut elapsed_fallback: Option<f64> = None;
                for field in record.fields() {
                    match field.name() {
                        "total_distance" => {
                            if let Some(v) = value_as_f64(field.value())
                                && v >= 0.0
                            {
                                lap.distance_m = Some(v);
                            }
                        }
                        "total_timer_time" => {
                            if let Some(v) = value_as_f64(field.value())
                                && v > 0.0
                            {
                                lap.duration_secs = Some(v);
                            }
                        }
                        "total_elapsed_time" => {
                            if let Some(v) = value_as_f64(field.value())
                                && v > 0.0
                            {
                                elapsed_fallback = Some(v);
                            }
                        }
                        "enhanced_avg_speed" => {
                            if let Some(v) = value_as_f64(field.value())
                                && v > 0.0
                            {
                                lap.avg_speed_mps = Some(v);
                            }
                        }
                        "avg_speed" => {
                            if lap.avg_speed_mps.is_none()
                                && let Some(v) = value_as_f64(field.value())
                                && v > 0.0
                            {
                                lap.avg_speed_mps = Some(v);
                            }
                        }
                        "avg_heart_rate" => {
                            if let Some(v) = value_as_f64(field.value())
                                && v > 0.0
                            {
                                lap.avg_hr_bpm = Some(v.round() as u16);
                            }
                        }
                        "total_ascent" => {
                            if let Some(v) = value_as_f64(field.value())
                                && v >= 0.0
                            {
                                lap.ascent_m = Some(v);
                            }
                        }
                        "avg_power" => {
                            if let Some(v) = value_as_f64(field.value())
                                && v > 0.0
                            {
                                lap.avg_power_w = Some(v.round() as u16);
                            }
                        }
                        "avg_cadence" => {
                            if let Some(v) = value_as_f64(field.value())
                                && v > 0.0
                            {
                                lap.avg_cadence_rpm = Some(v.round() as u16);
                            }
                        }
                        _ => {}
                    }
                }
                if lap.duration_secs.is_none() {
                    lap.duration_secs = elapsed_fallback;
                }
                if lap.avg_speed_mps.is_none()
                    && let (Some(d), Some(t)) = (lap.distance_m, lap.duration_secs)
                    && t > 0.0
                {
                    lap.avg_speed_mps = Some(d / t);
                }
                laps.push(lap);
            }
            MesgNum::Record => {
                let mut ts: Option<DateTime<Utc>> = None;
                let mut distance_m: Option<f64> = None;
                let mut raw_lat: Option<f64> = None;
                let mut raw_lon: Option<f64> = None;
                let mut altitude_m: Option<f64> = None;
                let mut enhanced_alt: Option<f64> = None;
                let mut speed_mps: Option<f64> = None;
                let mut enhanced_spd: Option<f64> = None;
                let mut hr_bpm: Option<u16> = None;
                let mut cadence_rpm: Option<u16> = None;
                let mut power_w: Option<u16> = None;

                for field in record.fields() {
                    match field.name() {
                        "timestamp" => {
                            if let Value::Timestamp(dt) = field.value() {
                                ts = Some(dt.with_timezone(&Utc));
                            }
                        }
                        "distance" => {
                            if let Some(v) = value_as_f64(field.value())
                                && v.is_finite()
                                && v >= 0.0
                            {
                                distance_m = Some(v);
                            }
                        }
                        "position_lat" => {
                            if let Some(v) = value_as_f64(field.value()) {
                                raw_lat = semicircles_to_degrees(v);
                            }
                        }
                        "position_long" => {
                            if let Some(v) = value_as_f64(field.value()) {
                                raw_lon = semicircles_to_degrees(v);
                            }
                        }
                        "enhanced_altitude" => {
                            if let Some(v) = value_as_f64(field.value())
                                && v.is_finite()
                                && (-500.0..=9000.0).contains(&v)
                            {
                                enhanced_alt = Some(v);
                            }
                        }
                        "altitude" => {
                            if let Some(v) = value_as_f64(field.value())
                                && v.is_finite()
                                && (-500.0..=9000.0).contains(&v)
                            {
                                altitude_m = Some(v);
                            }
                        }
                        "enhanced_speed" => {
                            if let Some(v) = value_as_f64(field.value())
                                && v.is_finite()
                                && (0.0..=50.0).contains(&v)
                            {
                                enhanced_spd = Some(v);
                            }
                        }
                        "speed" => {
                            if let Some(v) = value_as_f64(field.value())
                                && v.is_finite()
                                && (0.0..=50.0).contains(&v)
                            {
                                speed_mps = Some(v);
                            }
                        }
                        "heart_rate" => {
                            if let Some(v) = value_as_f64(field.value())
                                && (25.0..=250.0).contains(&v)
                            {
                                hr_bpm = Some(v.round() as u16);
                            }
                        }
                        "cadence" => {
                            if let Some(v) = value_as_f64(field.value())
                                && (0.0..=250.0).contains(&v)
                            {
                                cadence_rpm = Some(v.round() as u16);
                            }
                        }
                        "power" => {
                            if let Some(v) = value_as_f64(field.value())
                                && (0.0..=4000.0).contains(&v)
                            {
                                power_w = Some(v.round() as u16);
                            }
                        }
                        _ => {}
                    }
                }

                let (lat_deg, lon_deg) = match valid_gps_pair(raw_lat, raw_lon) {
                    Some((lat, lon)) => (Some(lat), Some(lon)),
                    None => (None, None),
                };
                let altitude_m = enhanced_alt.or(altitude_m);
                let speed_mps = enhanced_spd.or(speed_mps);

                if lat_deg.is_none()
                    && altitude_m.is_none()
                    && speed_mps.is_none()
                    && hr_bpm.is_none()
                    && cadence_rpm.is_none()
                    && power_w.is_none()
                {
                    continue;
                }

                if first_ts.is_none() {
                    first_ts = ts;
                }
                let elapsed_secs = match (first_ts, ts) {
                    (Some(start), Some(cur)) => {
                        (cur - start).num_milliseconds().max(0) as f64 / 1000.0
                    }
                    _ => raw_points.len() as f64,
                };

                raw_points.push(TrackPoint {
                    timestamp: ts,
                    elapsed_secs,
                    distance_m,
                    lat_deg,
                    lon_deg,
                    altitude_m,
                    speed_mps,
                    hr_bpm,
                    cadence_rpm,
                    power_w,
                });
            }
            _ => {}
        }
    }

    if total_calories > 0 {
        sensors.calories_kcal = Some(total_calories);
    }

    // Backfill sensor maxima/averages from records if session header omitted them.
    if sensors.max_hr_bpm.is_none() {
        sensors.max_hr_bpm = raw_points.iter().filter_map(|p| p.hr_bpm).max();
    }
    if sensors.avg_cadence_rpm.is_none() {
        let mut sum = 0u64;
        let mut count = 0u64;
        for rpm in raw_points
            .iter()
            .filter_map(|p| p.cadence_rpm)
            .filter(|&c| c > 0)
        {
            sum += u64::from(rpm);
            count += 1;
        }
        if let Some(avg) = sum.checked_div(count) {
            sensors.avg_cadence_rpm = Some(avg as u16);
        }
    }
    if sensors.avg_power_w.is_none() {
        let mut sum = 0u64;
        let mut count = 0u64;
        for w in raw_points.iter().filter_map(|p| p.power_w) {
            sum += u64::from(w);
            count += 1;
        }
        if let Some(avg) = sum.checked_div(count) {
            sensors.avg_power_w = Some(avg as u16);
        }
    }

    Ok((raw_points, sensors, laps))
}

/// Downsamples `points` evenly to at most `max_points`, preserving exact first and last points.
fn downsample_points(points: &[TrackPoint], max_points: usize) -> Vec<TrackPoint> {
    if points.len() <= max_points || max_points < 2 {
        return points.to_vec();
    }
    let last = points.len() - 1;
    let mut out = Vec::with_capacity(max_points);
    for i in 0..max_points {
        let idx = (i * last) / (max_points - 1);
        out.push(points[idx].clone());
    }
    out
}

/// Lazy-loads full telemetry (GPS trace, elevation/speed/HR/cadence/power streams, sensor summary,
/// and laps) from a single `.fit` file for the Activity Inspection view.
pub fn parse_fit_telemetry(path: &Path) -> Result<ActivityTelemetry, String> {
    let (raw_points, sensors, laps) = parse_raw_records_and_telemetry(path)?;
    Ok(build_telemetry(raw_points, sensors, laps))
}

/// Builds an [`ActivityTelemetry`] from raw trackpoints, sensors, and laps (also reusable in tests).
#[must_use]
pub fn build_telemetry(
    raw_points: Vec<TrackPoint>,
    sensors: SensorSummary,
    laps: Vec<LapSplit>,
) -> ActivityTelemetry {
    let mut raw_gps_count = 0usize;
    let mut min_lat = f64::INFINITY;
    let mut max_lat = f64::NEG_INFINITY;
    let mut min_lon = f64::INFINITY;
    let mut max_lon = f64::NEG_INFINITY;

    for p in &raw_points {
        if let (Some(lat), Some(lon)) = (p.lat_deg, p.lon_deg) {
            raw_gps_count += 1;
            min_lat = min_lat.min(lat);
            max_lat = max_lat.max(lat);
            min_lon = min_lon.min(lon);
            max_lon = max_lon.max(lon);
        }
    }

    let gps_bounds = if raw_gps_count >= 2 && min_lat.is_finite() {
        Some((min_lat, max_lat, min_lon, max_lon))
    } else {
        None
    };

    let points = downsample_points(&raw_points, 480);
    let has_elevation = points.iter().filter(|p| p.altitude_m.is_some()).count() >= 2;
    let has_speed = points.iter().filter(|p| p.speed_mps.is_some()).count() >= 2;
    let has_hr = points.iter().filter(|p| p.hr_bpm.is_some()).count() >= 2;
    let has_cadence = points.iter().filter(|p| p.cadence_rpm.is_some()).count() >= 2;
    let has_power = points.iter().filter(|p| p.power_w.is_some()).count() >= 2;

    ActivityTelemetry {
        points,
        raw_gps_count,
        gps_bounds,
        sensors,
        laps,
        has_elevation,
        has_speed,
        has_hr,
        has_cadence,
        has_power,
    }
}

/// Exports a `.fit` file's full-resolution GPS trackpoints into a standard GPX 1.1 XML string.
pub fn export_fit_to_gpx(path: &Path, title: &str, sport: &str) -> Result<String, String> {
    let (raw_points, _, _) = parse_raw_records_and_telemetry(path)?;
    gpx_from_points(&raw_points, title, sport)
}

/// Serializes raw trackpoints into a standards-compliant GPX 1.1 document with Garmin
/// `TrackPointExtension` heart rate / cadence fields when present.
pub fn gpx_from_points(points: &[TrackPoint], title: &str, sport: &str) -> Result<String, String> {
    let gps_points: Vec<&TrackPoint> = points
        .iter()
        .filter(|p| p.lat_deg.is_some() && p.lon_deg.is_some())
        .collect();
    if gps_points.is_empty() {
        return Err("This activity has no GPS trackpoints to export as GPX.".to_owned());
    }

    let name = if title.trim().is_empty() {
        "EdgeSync Activity"
    } else {
        title.trim()
    };
    let sport_type = if sport.trim().is_empty() {
        "cycling"
    } else {
        sport.trim()
    };

    let mut xml = String::with_capacity(gps_points.len() * 140 + 512);
    xml.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    xml.push_str(
        "<gpx version=\"1.1\" creator=\"EdgeSync\" \
         xmlns=\"http://www.topografix.com/GPX/1/1\" \
         xmlns:gpxtpx=\"http://www.garmin.com/xmlschemas/TrackPointExtension/v1\">\n",
    );
    if let Some(first_ts) = gps_points.iter().find_map(|p| p.timestamp) {
        xml.push_str("  <metadata>\n");
        xml.push_str(&format!(
            "    <time>{}</time>\n",
            first_ts.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
        ));
        xml.push_str("  </metadata>\n");
    }
    xml.push_str("  <trk>\n");
    xml.push_str(&format!("    <name>{}</name>\n", escape_xml(name)));
    xml.push_str(&format!("    <type>{}</type>\n", escape_xml(sport_type)));
    xml.push_str("    <trkseg>\n");

    for p in gps_points {
        let (Some(lat), Some(lon)) = (p.lat_deg, p.lon_deg) else {
            continue;
        };
        xml.push_str(&format!(
            "      <trkpt lat=\"{lat:.7}\" lon=\"{lon:.7}\">\n"
        ));
        if let Some(ele) = p.altitude_m {
            xml.push_str(&format!("        <ele>{ele:.1}</ele>\n"));
        }
        if let Some(ts) = p.timestamp {
            xml.push_str(&format!(
                "        <time>{}</time>\n",
                ts.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
            ));
        }
        if p.hr_bpm.is_some() || p.cadence_rpm.is_some() || p.power_w.is_some() {
            xml.push_str("        <extensions>\n");
            if let Some(w) = p.power_w {
                xml.push_str(&format!("          <power>{w}</power>\n"));
            }
            if p.hr_bpm.is_some() || p.cadence_rpm.is_some() {
                xml.push_str("          <gpxtpx:TrackPointExtension>\n");
                if let Some(hr) = p.hr_bpm {
                    xml.push_str(&format!("            <gpxtpx:hr>{hr}</gpxtpx:hr>\n"));
                }
                if let Some(cad) = p.cadence_rpm {
                    xml.push_str(&format!("            <gpxtpx:cad>{cad}</gpxtpx:cad>\n"));
                }
                xml.push_str("          </gpxtpx:TrackPointExtension>\n");
            }
            xml.push_str("        </extensions>\n");
        }
        xml.push_str("      </trkpt>\n");
    }

    xml.push_str("    </trkseg>\n");
    xml.push_str("  </trk>\n");
    xml.push_str("</gpx>\n");
    Ok(xml)
}

fn escape_xml(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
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

    #[test]
    fn builds_downsampled_telemetry_and_exports_valid_gpx() {
        let start = Utc.with_ymd_and_hms(2026, 10, 12, 7, 14, 5).unwrap();
        let raw: Vec<TrackPoint> = (0..1000)
            .map(|i| TrackPoint {
                timestamp: Some(start + chrono::Duration::seconds(i * 5)),
                elapsed_secs: (i * 5) as f64,
                distance_m: Some(i as f64 * 45.0),
                lat_deg: Some(40.015 + (i as f64) * 0.0001),
                lon_deg: Some(-105.270 + (i as f64) * 0.00012),
                altitude_m: Some(1650.0 + ((i as f64) * 0.02).sin() * 120.0),
                speed_mps: Some(8.5),
                hr_bpm: Some(148 + (i % 20) as u16),
                cadence_rpm: Some(86),
                power_w: Some(225),
            })
            .collect();

        let telemetry = build_telemetry(raw.clone(), SensorSummary::default(), Vec::new());
        assert_eq!(telemetry.raw_gps_count, 1000);
        assert_eq!(telemetry.points.len(), 480);
        assert!(telemetry.has_gps());
        assert!(telemetry.has_elevation);
        assert!(telemetry.has_speed);
        assert!(telemetry.has_hr);
        assert!(telemetry.has_cadence);
        assert!(telemetry.has_power);
        assert_eq!(telemetry.points.first(), raw.first());
        assert_eq!(telemetry.points.last(), raw.last());

        let gpx =
            gpx_from_points(&raw[..3], "Ridge & Climb <Test>", "Road Cycling").expect("gpx export");
        assert!(gpx.contains("<name>Ridge &amp; Climb &lt;Test&gt;</name>"));
        assert!(gpx.contains("<type>Road Cycling</type>"));
        assert!(gpx.contains("<ele>1650.0</ele>"));
        assert!(gpx.contains("<gpxtpx:hr>148</gpxtpx:hr>"));
        assert!(gpx.contains("<gpxtpx:cad>86</gpxtpx:cad>"));
        assert!(gpx.contains("<power>225</power>"));
        assert_eq!(gpx.matches("<trkpt ").count(), 3);
    }

    #[test]
    fn gpx_export_rejects_indoor_activity_without_gps() {
        let indoor = vec![TrackPoint {
            timestamp: None,
            elapsed_secs: 0.0,
            distance_m: Some(100.0),
            lat_deg: None,
            lon_deg: None,
            altitude_m: None,
            speed_mps: Some(9.0),
            hr_bpm: Some(150),
            cadence_rpm: Some(90),
            power_w: Some(240),
        }];
        assert!(gpx_from_points(&indoor, "Trainer", "Indoor Cycling").is_err());
    }
}
