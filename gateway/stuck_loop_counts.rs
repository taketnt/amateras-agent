//! Serialize restart counters and preserve their session and turn ownership across crashes.
use crate::utils::files::{atomic_json_write, read_json_or_empty};
use serde_json::{json, Value};
use std::{collections::BTreeMap, fs, io, path::Path, sync::Mutex};
static LOCK: Mutex<()> = Mutex::new(());
pub type Strike = (String, Option<String>);
pub type Strikes = BTreeMap<String, Option<Strike>>;
#[derive(Default)]
struct State {
    counts: BTreeMap<String, i64>,
    marks: BTreeMap<String, Strike>,
}
impl State {
    fn load(path: &Path) -> Self {
        let raw = read_json_or_empty(path);
        let mut state = Self::default();
        for (key, value) in &raw {
            if key == "_strikes" {
                continue;
            }
            if let Some(count) = value.as_i64() {
                state.counts.insert(key.clone(), count);
            }
        }
        if let Some(marks) = raw.get("_strikes").and_then(Value::as_object) {
            for (key, value) in marks {
                if state.counts.contains_key(key) {
                    if let Ok(mark) = serde_json::from_value(value.clone()) {
                        state.marks.insert(key.clone(), mark);
                    }
                }
            }
        }
        state
    }
    fn save(&self, path: &Path) -> io::Result<()> {
        if self.counts.is_empty() {
            return match fs::remove_file(path) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                r => r,
            };
        }
        let mut data = json!(self.counts);
        if !self.marks.is_empty() {
            data["_strikes"] = json!(self.marks)
        }
        atomic_json_write(path, &data)
    }
    fn strike(&mut self, key: &str, mark: Option<&Strike>) {
        if let (Some((sid, turn)), Some((previous, last))) = (mark, self.marks.get(key)) {
            if sid != previous {
                self.counts.remove(key);
            } else if turn.as_deref().is_some_and(|s| !s.is_empty()) && last == turn {
                return;
            }
        }
        let count = self.counts.entry(key.to_owned()).or_default();
        *count = count.saturating_add(1);
        if let Some(m) = mark {
            self.marks.insert(key.to_owned(), m.clone());
        } else {
            self.marks.remove(key);
        }
    }
}
pub fn read_restart_failure_counts(path: &Path) -> BTreeMap<String, i64> {
    State::load(path).counts
}
fn update(path: &Path, strikes: &Strikes, replace: bool) -> io::Result<()> {
    let _guard = LOCK
        .lock()
        .map_err(|_| io::Error::other("counter lock poisoned"))?;
    let mut state = State::load(path);
    if replace {
        state.counts.retain(|k, _| strikes.contains_key(k));
        state.marks.retain(|k, _| strikes.contains_key(k));
    }
    for (k, v) in strikes {
        if k == "_strikes" {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "reserved counter name",
            ));
        }
        state.strike(k, v.as_ref());
    }
    state.save(path)
}
pub fn increment_restart_failure_counts(path: &Path, strikes: &Strikes) -> io::Result<()> {
    update(path, strikes, true)
}
pub fn add_restart_failure_counts(path: &Path, strikes: &Strikes) -> io::Result<()> {
    update(path, strikes, false)
}
pub fn drop_restart_failure_counts(path: &Path, keys: &[String]) -> io::Result<()> {
    let _guard = LOCK
        .lock()
        .map_err(|_| io::Error::other("counter lock poisoned"))?;
    let mut state = State::load(path);
    let before = state.counts.len();
    for k in keys {
        state.counts.remove(k);
        state.marks.remove(k);
    }
    if before != state.counts.len() {
        state.save(path)?
    }
    Ok(())
}
pub fn clear_restart_failure_count(path: &Path, key: &str) -> io::Result<()> {
    drop_restart_failure_counts(path, &[key.to_owned()])
}
pub fn count_crash_left_turns(
    path: &Path,
    max_age: u64,
    read: impl FnOnce(u64) -> io::Result<Strikes>,
) -> io::Result<()> {
    let strikes = read(max_age)?;
    if !strikes.is_empty() {
        add_restart_failure_counts(path, &strikes)?
    }
    Ok(())
}
pub fn suspend_stuck_loop_sessions(
    path: &Path,
    threshold: i64,
    suspend: impl FnOnce(&[String]) -> io::Result<Vec<String>>,
) -> io::Result<usize> {
    let snapshot = State::load(path);
    let keys: Vec<_> = snapshot
        .counts
        .iter()
        .filter(|(_, n)| **n >= threshold)
        .map(|(k, _)| k.clone())
        .collect();
    if keys.is_empty() {
        return Ok(0);
    }
    let suspended = suspend(&keys)?;
    let _guard = LOCK
        .lock()
        .map_err(|_| io::Error::other("counter lock poisoned"))?;
    let mut state = State::load(path);
    for k in keys {
        if state.counts.get(&k) == snapshot.counts.get(&k)
            && state.marks.get(&k) == snapshot.marks.get(&k)
        {
            state.counts.remove(&k);
            state.marks.remove(&k);
        }
    }
    state.save(path)?;
    Ok(suspended.len())
}
