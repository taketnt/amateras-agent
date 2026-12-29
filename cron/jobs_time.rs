//! Cron time knobs, UTC instants and pinned IANA wall time.
use super::jobs_normalize::truthy;
use serde_json::Value;
use std::{
    collections::HashSet,
    fs,
    sync::{LazyLock, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};
pub const TIMEZONE_KEY: &str = "timezone";
pub const GRACE_KEY: &str = "grace_minutes";
pub const JITTER_KEY: &str = "jitter_seconds";
pub const MIN_GRACE_MINUTES: i64 = 0;
pub const MAX_GRACE_MINUTES: i64 = 1440;
pub const MAX_JITTER_SECONDS: i64 = 3600;
static WARNED: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

pub fn reset_warning_state() {
    WARNED.lock().unwrap().clear();
}
fn warn_once(kind: &str, value: &Value, detail: &str) {
    let key = format!("{kind}:{value}");
    if WARNED.lock().unwrap().insert(key) {
        eprintln!("Invalid job {kind} {value} ({detail}). Using profile default. Fix with amateras cron edit.");
    }
}

pub fn now_epoch() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or_else(|e| -e.duration().as_secs_f64(), |d| d.as_secs_f64())
}

fn whole(value: &Value, field: &str, max: i64, signed: bool) -> Result<Option<i64>, String> {
    let n = match value {
        Value::Null => return Ok(None),
        Value::String(s) if s.trim().is_empty() => return Ok(None),
        Value::String(s) if signed || s.trim().bytes().all(|b| b.is_ascii_digit()) => {
            s.trim().parse().ok()
        }
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_f64().filter(|v| v.fract() == 0.0).map(|v| v as i64)),
        _ => None,
    }
    .ok_or_else(|| format!("{field} must be a whole number, got {value}"))?;
    if !(0..=max).contains(&n) {
        return Err(format!("{field} must be between 0 and {max}, got {n}"));
    }
    Ok(Some(n))
}
pub fn normalize_grace_minutes(value: &Value) -> Result<Option<i64>, String> {
    whole(value, GRACE_KEY, MAX_GRACE_MINUTES, true)
}
pub fn normalize_jitter_seconds(value: &Value) -> Result<Option<i64>, String> {
    Ok(whole(value, JITTER_KEY, MAX_JITTER_SECONDS, false)?.filter(|n| *n != 0))
}
pub fn grace_seconds_override(value: &Value) -> Option<i64> {
    match normalize_grace_minutes(value) {
        Ok(n) => n.map(|n| n * 60),
        Err(msg) => {
            warn_once(GRACE_KEY, value, &msg);
            None
        }
    }
}

pub fn prune_inherited_knobs(record: &mut Value) {
    if let Some(map) = record.as_object_mut() {
        map.retain(|k, v| match k.as_str() {
            TIMEZONE_KEY | JITTER_KEY => truthy(v),
            GRACE_KEY => !v.is_null(),
            _ => true,
        })
    }
}

// Transition instants are in UTC. For a forward gap or backward fold, use
// the offset in effect before the transition (datetime's default fold=0).
struct Zone {
    initial: i32,
    changes: Vec<(i64, i32)>,
}
impl Zone {
    fn local_offset(&self, wall: i64) -> i32 {
        let mut offset = self.initial;
        for &(at, next) in &self.changes {
            if wall < at.saturating_add(offset.max(next) as i64) {
                break;
            }
            offset = next;
        }
        offset
    }

    fn from_tzif(bytes: &[u8]) -> Option<Self> {
        fn header(b: &[u8]) -> Option<[usize; 6]> {
            if b.get(..4)? != b"TZif" {
                return None;
            }
            let mut counts = [0; 6];
            for (slot, chunk) in counts.iter_mut().zip(b.get(20..44)?.chunks(4)) {
                *slot = usize::try_from(u32::from_be_bytes(chunk.try_into().ok()?)).ok()?;
                if *slot > b.len() {
                    return None;
                }
            }
            Some(counts)
        }
        let [utc, std, leap, trans, types, chars] = header(bytes)?;
        let (table, width) = if bytes[4] == 0 {
            (bytes, 4)
        } else {
            let skip = 44 + utc + std + leap * 8 + trans * 5 + types * 6 + chars;
            (bytes.get(skip..)?, 8)
        };
        let [_, _, _, count, types, _] = header(table)?;
        if types == 0 || types > 256 {
            return None;
        }
        let times = table.get(44..44 + count * width)?;
        let indexes = table.get(44 + times.len()..44 + times.len() + count)?;
        let records = table.get(44 + times.len() + count..)?;
        let offset = |i: usize| -> Option<i32> {
            if i >= types {
                return None;
            }
            Some(i32::from_be_bytes(
                records.get(i * 6..i * 6 + 4)?.try_into().ok()?,
            ))
        };
        let mut changes = Vec::with_capacity(count);
        for (chunk, &i) in times.chunks_exact(width).zip(indexes) {
            let at = if width == 8 {
                i64::from_be_bytes(chunk.try_into().ok()?)
            } else {
                i32::from_be_bytes(chunk.try_into().ok()?) as i64
            };
            changes.push((at, offset(i as usize)?));
        }
        Some(Self {
            initial: offset(0)?,
            changes,
        })
    }
}
fn zone(name: &str) -> Option<Zone> {
    if matches!(name, "UTC" | "GMT" | "Etc/UTC" | "Etc/GMT") {
        return Some(Zone {
            initial: 0,
            changes: Vec::new(),
        });
    }
    if name.split('/').any(|s| {
        s.is_empty()
            || s == "."
            || s == ".."
            || !s
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_+-.".contains(&b))
    }) {
        return None;
    }
    for root in [
        "/usr/share/zoneinfo",
        "/usr/share/lib/zoneinfo",
        "/usr/lib/zoneinfo",
    ] {
        if let Ok(bytes) = fs::read(std::path::Path::new(root).join(name)) {
            return Zone::from_tzif(&bytes);
        }
    }
    None
}
pub fn normalize_timezone(value: &Value) -> Result<Option<String>, String> {
    if value.is_null() {
        return Ok(None);
    }
    let name = value
        .as_str()
        .ok_or("timezone must be an IANA name")?
        .trim();
    if name.is_empty() {
        return Ok(None);
    }
    zone(name).ok_or_else(|| {
        format!("Unknown timezone {name:?}. Use an IANA name such as Asia/Hong_Kong.")
    })?;
    Ok(Some(name.into()))
}
pub fn zone_for_job(job: &Value) -> Option<String> {
    let value = if job.is_object() {
        &job[TIMEZONE_KEY]
    } else {
        job
    };
    value.as_str()?;
    normalize_timezone(value).unwrap_or_else(|e| {
        warn_once(TIMEZONE_KEY, value, &e);
        None
    })
}

fn leap(year: i64) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}
fn year_start(year: i64) -> i64 {
    let y = year - 1;
    365 * y + y / 4 - y / 100 + y / 400 - 719162
}
fn month_days(year: i64, month: i64) -> i64 {
    match month {
        2 => 28 + i64::from(leap(year)),
        4 | 6 | 9 | 11 => 30,
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        _ => 0,
    }
}
fn digits(s: &str) -> Option<i64> {
    if !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}
fn clock_seconds(s: &str) -> Option<f64> {
    let (text, frac) = s
        .split_once(['.', ','])
        .map_or((s, None), |(t, f)| (t, Some(f)));
    let compact = text.replace(':', "");
    if !compact.is_ascii() || !matches!(compact.len(), 2 | 4 | 6) {
        return None;
    }
    if text.contains(':') && !text.split(':').all(|s| s.len() == 2) {
        return None;
    }
    let h = digits(&compact[..2])?;
    let m = if compact.len() > 2 {
        digits(&compact[2..4])?
    } else {
        0
    };
    let sec = if compact.len() > 4 {
        digits(&compact[4..])?
    } else {
        0
    };
    if h > 23 || m > 59 || sec > 59 {
        return None;
    }
    let fraction = if let Some(f) = frac {
        if f.is_empty() || !f.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let len = f.len().min(6);
        digits(&f[..len])? as f64 / 10_f64.powi(len as i32)
    } else {
        0.0
    };
    Some((h * 3600 + m * 60 + sec) as f64 + fraction)
}

fn iso_parts(s: &str) -> Option<(f64, Option<f64>)> {
    let year = digits(s.get(..4)?)?;
    if year == 0 {
        return None;
    }
    let (m, d, tail) = if s.get(4..5)? == "-" {
        if s.get(7..8) != Some("-") {
            return None;
        }
        (digits(s.get(5..7)?)?, digits(s.get(8..10)?)?, s.get(10..)?)
    } else {
        (digits(s.get(4..6)?)?, digits(s.get(6..8)?)?, s.get(8..)?)
    };
    if !(1..=month_days(year, m)).contains(&d) {
        return None;
    }
    let days = year_start(year) + (1..m).map(|n| month_days(year, n)).sum::<i64>() + d - 1;
    let midnight = (days * 86400) as f64;
    if tail.is_empty() {
        return Some((midnight, None));
    }
    let time = tail.strip_prefix(['T', ' ', 't'])?;
    let (clock, offset) = if let Some(t) = time.strip_suffix('Z') {
        (t, Some(0.0))
    } else if let Some(pos) = time.find(['+', '-']) {
        let sign = if time.as_bytes()[pos] == b'+' {
            1.0
        } else {
            -1.0
        };
        (&time[..pos], Some(sign * clock_seconds(&time[pos + 1..])?))
    } else {
        (time, None)
    };
    Some((midnight + clock_seconds(clock)?, offset))
}

pub fn parse_iso(value: &str) -> Option<f64> {
    let (wall, offset) = iso_parts(value)?;
    Some(wall - offset?)
}
pub fn parse_aware(value: &str) -> Option<f64> {
    oneshot_instant(value, None)
}
pub fn oneshot_instant(value: &str, pinned: Option<&str>) -> Option<f64> {
    let (wall, offset) = iso_parts(value)?;
    if let Some(offset) = offset {
        return Some(wall - offset);
    }
    let offset = if let Some(name) = pinned {
        zone(name)?.local_offset(wall.floor() as i64)
    } else {
        std::env::var("TZ")
            .ok()
            .and_then(|s| zone(&s))
            .or_else(|| {
                fs::read("/etc/localtime")
                    .ok()
                    .and_then(|b| Zone::from_tzif(&b))
            })
            .map_or(0, |z| z.local_offset(wall.floor() as i64))
    };
    Some(wall - f64::from(offset))
}

pub fn utc_iso(epoch: f64) -> String {
    if !epoch.is_finite()
        || !(year_start(1) as f64 * 86400.0..year_start(10000) as f64 * 86400.0).contains(&epoch)
    {
        return String::new();
    }
    let micros = (epoch * 1e6).round() as i64;
    let seconds = micros.div_euclid(1_000_000);
    let day = seconds.div_euclid(86400);
    let mut year = 1;
    let mut high = 10000;
    while high - year > 1 {
        let mid = (year + high) / 2;
        if year_start(mid) <= day {
            year = mid;
        } else {
            high = mid;
        }
    }
    let mut d = day - year_start(year) + 1;
    let mut m = 1;
    while d > month_days(year, m) {
        d -= month_days(year, m);
        m += 1;
    }
    let t = seconds.rem_euclid(86400);
    let mut iso = format!(
        "{year:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}",
        t / 3600,
        t / 60 % 60,
        t % 60
    );
    let fraction = micros.rem_euclid(1_000_000);
    if fraction != 0 {
        iso.push_str(&format!(".{fraction:06}"));
    }
    iso.push_str("+00:00");
    iso
}

fn schedule_zone(name: Option<&str>) -> Option<Zone> {
    if let Some(name) = name {
        return zone(name);
    }
    Some(
        std::env::var("TZ")
            .ok()
            .and_then(|s| zone(&s))
            .or_else(|| {
                fs::read("/etc/localtime")
                    .ok()
                    .and_then(|bytes| Zone::from_tzif(&bytes))
            })
            .unwrap_or_else(|| Zone {
                initial: 0,
                changes: Vec::new(),
            }),
    )
}

fn offset_iso(wall: f64, offset: i64) -> Option<String> {
    let stamp = utc_iso(wall);
    let date = stamp.strip_suffix("+00:00")?;
    let sign = if offset < 0 { '-' } else { '+' };
    let offset = offset.abs();
    let mut out = format!("{date}{sign}{:02}:{:02}", offset / 3600, offset / 60 % 60);
    if offset % 60 != 0 {
        out.push_str(&format!(":{:02}", offset % 60));
    }
    Some(out)
}

pub(super) fn schedule_timestamp(input: &str, name: Option<&str>) -> Option<String> {
    let (wall, offset) = iso_parts(input)?;
    let offset = match offset {
        Some(n) => n as i64,
        None => schedule_zone(name)?.local_offset(wall.floor() as i64) as i64,
    };
    offset_iso(wall, offset)
}

pub(super) fn schedule_wall(epoch: f64, name: Option<&str>) -> Option<f64> {
    let z = schedule_zone(name)?;
    let i = z.changes.partition_point(|&(at, _)| (at as f64) <= epoch);
    let offset = if i == 0 {
        z.initial
    } else {
        z.changes[i - 1].1
    };
    let wall = epoch + f64::from(offset);
    (!utc_iso(wall).is_empty()).then_some(wall)
}

pub(super) fn schedule_instant_iso(epoch: f64, name: Option<&str>) -> Option<String> {
    let wall = schedule_wall(epoch, name)?;
    offset_iso(wall, (wall - epoch).round() as i64)
}

// A fall-back wall time may denote two instants. Prefer fold 0 unless it
// has already passed, then select fold 1 only within the repeated hour.
pub(super) fn schedule_candidate(wall: f64, after: f64, name: Option<&str>) -> Option<String> {
    let z = schedule_zone(name)?;
    let mut offset = z.local_offset(wall.floor() as i64);
    if wall - f64::from(offset) <= after {
        let mut previous = z.initial;
        for &(at, next) in &z.changes {
            if next < previous
                && wall >= at as f64 + f64::from(next)
                && wall < at as f64 + f64::from(previous)
            {
                offset = next;
                break;
            }
            previous = next;
        }
    }
    if wall - f64::from(offset) <= after {
        return None;
    }
    offset_iso(wall, i64::from(offset))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn knobs_treat_zero_grace_as_explicit() {
        let mut record = json!({"timezone":"","grace_minutes":0,"jitter_seconds":0});
        prune_inherited_knobs(&mut record);
        assert_eq!(record, json!({"grace_minutes":0}));
        assert_eq!(grace_seconds_override(&json!("+15")), Some(900));
        assert_eq!(normalize_jitter_seconds(&json!(0)).unwrap(), None);
        for input in [json!(true), json!(3.1), json!("+2"), json!(3601)] {
            assert!(normalize_jitter_seconds(&input).is_err());
        }
        assert!(normalize_timezone(&json!("../etc/passwd")).is_err());
    }
    #[test]
    fn utc_roundtrip_and_calendar() {
        assert_eq!(utc_iso(0.0), "1970-01-01T00:00:00+00:00");
        assert_eq!(parse_iso("1970-01-01T09:00:00+09:00"), Some(0.0));
        assert_eq!(utc_iso(-0.125), "1969-12-31T23:59:59.875000+00:00");
        assert_eq!(parse_iso("2023-02-29T12:00Z"), None);
        assert_eq!(parse_iso("2024-02-29T12:00"), None);
        let exact = "2024-02-29T23:59:59.001002+00:00";
        assert_eq!(utc_iso(parse_iso(exact).unwrap()), exact);
    }
    #[test]
    fn offset_wins_and_dst_selects_first_fold() {
        assert_eq!(
            oneshot_instant("1970-01-01T00:00Z", Some("Asia/Tokyo")),
            Some(0.0)
        );
        if zone("America/New_York").is_some() {
            for (wall, actual) in [
                ("2026-11-01T01:30", "2026-11-01T05:30Z"),
                ("2026-03-08T02:30", "2026-03-08T07:30Z"),
            ] {
                assert_eq!(
                    oneshot_instant(wall, Some("America/New_York")),
                    parse_iso(actual)
                );
            }
        }
    }
}
