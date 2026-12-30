//! Profile-local hold markers bridge a gateway restart without extending
//! one-shot grace indefinitely.
use super::jobs_time::now_epoch;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    fs::{self, OpenOptions},
    hash::{BuildHasher, RandomState},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
};
const FILE: &str = "dispatch_held.json";
pub const TICK_SLACK_SECONDS: f64 = 60.0;
pub const MAX_EXTENSION_SECONDS: f64 = 1800.0;
static HOLD_SINCE: LazyLock<Mutex<HashMap<PathBuf, f64>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hold {
    pub since: f64,
    pub last: f64,
}

pub fn read(cron_dir: &Path) -> Option<Hold> {
    let text = fs::read_to_string(cron_dir.join(FILE)).ok()?;
    let value: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
    fn number(value: &Value) -> Option<f64> {
        value
            .as_f64()
            .or_else(|| value.as_str()?.trim().parse().ok())
            .filter(|n| n.is_finite())
    }
    Some(Hold {
        since: number(&value["since"])?,
        last: number(&value["last"])?,
    })
}

fn persist(dir: &Path, since: f64, last: f64) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(
        ".dispatch_{:016x}.tmp",
        RandomState::new().hash_one(FILE)
    ));
    let mut options = OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&tmp)?;
    let save = move |tmp: &Path| -> io::Result<()> {
        file.write_all(&serde_json::to_vec(&json!({"since":since,"last":last}))?)?;
        file.sync_all()?;
        drop(file);
        fs::rename(tmp, dir.join(FILE))
    };
    let result = save(&tmp);
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}
pub fn note_held(cron_dir: &Path, now: Option<f64>) {
    let now = now.unwrap_or_else(now_epoch);
    let mut held = HOLD_SINCE.lock().unwrap();
    let start = held.entry(cron_dir.to_owned()).or_insert_with(|| {
        read(cron_dir)
            .filter(|h| now - h.last <= 2.0 * TICK_SLACK_SECONDS)
            .map_or(now, |h| h.since)
    });
    let _ = persist(cron_dir, *start, now);
}
pub fn note_dispatching(cron_dir: &Path) {
    HOLD_SINCE.lock().unwrap().remove(cron_dir);
}
pub fn note_held_profiles<P: AsRef<Path>>(homes: impl IntoIterator<Item = P>) {
    for home in homes {
        note_held(&home.as_ref().join("cron"), None);
    }
}
pub fn grace_starts_at(cron_dir: &Path, due_at: f64, grace: f64) -> f64 {
    if let Some(h) = read(cron_dir) {
        if h.since - grace <= due_at
            && due_at <= h.last + TICK_SLACK_SECONDS
            && due_at >= h.last - MAX_EXTENSION_SECONDS
        {
            return due_at.max(h.last + TICK_SLACK_SECONDS);
        }
    }
    due_at
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hold_survives_restart_but_has_a_hard_cap() {
        let dir =
            std::env::temp_dir().join(format!("aa-held-{:x}", RandomState::new().hash_one(FILE)));
        note_held(&dir, Some(1000.0));
        note_dispatching(&dir);
        note_held(&dir, Some(1120.0));
        assert_eq!(
            read(&dir),
            Some(Hold {
                since: 1000.0,
                last: 1120.0
            })
        );
        assert_eq!(grace_starts_at(&dir, 880.0, 120.0), 1180.0);
        assert_eq!(grace_starts_at(&dir, 879.0, 120.0), 879.0);
        note_held(&dir, Some(3000.0));
        assert_eq!(grace_starts_at(&dir, 1199.0, 120.0), 1199.0);
        note_dispatching(&dir);
        note_held(&dir, Some(3121.0));
        assert_eq!(read(&dir).unwrap().since, 3121.0);
        note_dispatching(&dir);
        fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn profiles_keep_separate_hold_windows_and_accept_bom() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "aa-holds-{}-{}-{}",
        std::process::id(),
        now_epoch(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&dir).unwrap();
    let homes = [dir.join("a"), dir.join("b")];
    note_held_profiles(&homes);
    for home in homes {
        let cron = home.join("cron");
        let hold = read(&cron).unwrap();
        assert_eq!(hold.since, hold.last);
        note_dispatching(&cron);
        fs::write(cron.join(FILE), "\u{feff}{\"since\":\"100\",\"last\":2000}").unwrap();
        assert_eq!(grace_starts_at(&cron, 200., 0.), 2060.);
        assert_eq!(grace_starts_at(&cron, 199., 0.), 199.);
        fs::write(cron.join(FILE), "{}").unwrap();
        assert_eq!(read(&cron), None);
    }
    fs::remove_dir_all(dir).unwrap();
}
