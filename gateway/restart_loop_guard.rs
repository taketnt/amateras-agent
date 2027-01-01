//! Consecutive interrupted boots and successfully delivered notices use separate chains.
use crate::utils::files::atomic_json_write;
use serde_json::{json, Value};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::Mutex,
};
pub const DEFAULT_MAX_RESTARTS: usize = 3;
pub const DEFAULT_WINDOW_SECONDS: u64 = 60;
pub const DEFAULT_MAX_GAP_SECONDS: u64 = 300;
const MAX_STORED_BOOTS: usize = 50;
static UPDATE: Mutex<()> = Mutex::new(());
#[derive(Clone, Copy)]
pub struct GuardConfig {
    pub max_restarts: usize,
    pub window_seconds: u64,
    pub max_gap_seconds: u64,
}
impl Default for GuardConfig {
    fn default() -> Self {
        Self {
            max_restarts: DEFAULT_MAX_RESTARTS,
            window_seconds: DEFAULT_WINDOW_SECONDS,
            max_gap_seconds: DEFAULT_MAX_GAP_SECONDS,
        }
    }
}
impl GuardConfig {
    pub fn chain_gap(self) -> f64 {
        self.window_seconds.max(self.max_gap_seconds).max(1) as f64
    }
    fn tripped(self, n: usize) -> bool {
        self.max_restarts != 0 && n >= self.max_restarts
    }
}
pub fn state_path(home: &Path) -> PathBuf {
    home.join("gateway").join("restart_loop.json")
}
pub fn notice_state_path(process_home: &Path) -> PathBuf {
    process_home
        .join("gateway")
        .join("lifecycle_notice_loop.json")
}
pub fn chain_ending_at(boots: &[f64], now: f64, gap: f64) -> Vec<f64> {
    let mut times: Vec<_> = boots.iter().copied().filter(|t| t.is_finite()).collect();
    times.sort_by(f64::total_cmp);
    let mut prev = now;
    for (i, &t) in times.iter().enumerate().rev() {
        if t > now {
            continue;
        }
        if prev - t > gap {
            return times[i + 1..].to_vec();
        }
        prev = t;
    }
    times
}
fn load(path: &Path) -> io::Result<Value> {
    match fs::symlink_metadata(path) {
        Ok(m) if !m.is_file() || m.len() > 64 * 1024 => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid restart state",
            ))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(json!({})),
        Err(e) => return Err(e),
        _ => {}
    }
    let data = fs::read_to_string(path)?;
    Ok(serde_json::from_str(data.trim_start_matches('\u{feff}')).unwrap_or_else(|_| json!({})))
}
fn timestamps(v: &Value) -> Vec<f64> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_f64)
        .filter(|v| v.is_finite())
        .collect()
}
fn tail(times: &[f64]) -> &[f64] {
    &times[times.len().saturating_sub(MAX_STORED_BOOTS)..]
}
fn update<T>(path: PathBuf, now: f64, changes: impl FnOnce(&mut Value) -> T) -> io::Result<T> {
    if !now.is_finite() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid timestamp",
        ));
    }
    let _lock = UPDATE
        .lock()
        .map_err(|_| io::Error::other("restart state unavailable"))?;
    let mut data = load(&path)?;
    if !data.is_object() {
        data = json!({})
    }
    let result = changes(&mut data);
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?
    }
    atomic_json_write(&path, &data)?;
    Ok(result)
}
pub fn record_restart_interrupted_boot(
    home: &Path,
    now: f64,
    config: GuardConfig,
) -> io::Result<Vec<f64>> {
    update(state_path(home), now, |data| {
        let mut boots = chain_ending_at(&timestamps(&data["boots"]), now, config.chain_gap());
        boots.push(now);
        *data = json!({"boots":tail(&boots)});
        boots
    })
}
pub fn check_and_record(home: &Path, now: f64, config: GuardConfig) -> io::Result<bool> {
    Ok(config.tripped(record_restart_interrupted_boot(home, now, config)?.len()))
}
pub fn clear(home: &Path) -> io::Result<()> {
    let _lock = UPDATE
        .lock()
        .map_err(|_| io::Error::other("restart state unavailable"))?;
    match fs::remove_file(state_path(home)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}
pub fn notice_loop_tripped(process_home: &Path, now: f64, config: GuardConfig) -> io::Result<bool> {
    update(notice_state_path(process_home), now, |data| {
        let stored = timestamps(&data["boots"]);
        let mut chain = chain_ending_at(&stored, now, config.chain_gap());
        let start = match chain.first() {
            None => now,
            Some(t) if stored.iter().copied().min_by(f64::total_cmp) == Some(*t) => {
                data["start"].as_f64().unwrap_or(*t).min(*t)
            }
            Some(t) => *t,
        };
        let mut sent = timestamps(&data["sent"]);
        sent.retain(|&t| !chain.is_empty() && t >= start);
        chain.push(now);
        *data = json!({"boots":tail(&chain),"sent":tail(&sent),"start":start});
        config.tripped(sent.len())
    })
}
pub fn record_notice_delivered(process_home: &Path, now: f64) -> io::Result<()> {
    update(notice_state_path(process_home), now, |data| {
        let mut sent = timestamps(&data["sent"]);
        sent.push(now);
        data["sent"] = json!(tail(&sent));
    })
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        boots => [],
    }
}

crate::native::inputs::assign! {
    State {
        set_start ["start"],
    }
}
