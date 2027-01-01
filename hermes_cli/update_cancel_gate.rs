//! A single local commit/force/cancel decision per update action.
use crate::utils::files::{atomic_write, WriteOptions};
use serde_json::{json, Value};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

const PREFIX: &str = ".update-cancel-outcome-";
pub const CANCELLED_ACTIONS_LIMIT: usize = 64;

fn valid(id: &str) -> bool {
    (8..=128).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
}

struct Guard(PathBuf);
impl Drop for Guard {
    fn drop(&mut self) {
        let _ = fs::remove_dir(&self.0);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Cancel,
    Forced,
    Committed,
}

impl State {
    fn text(self) -> &'static str {
        match self {
            Self::Cancel => "cancel",
            Self::Forced => "forced",
            Self::Committed => "committed",
        }
    }
}

pub struct Gate {
    dir: PathBuf,
    id: String,
}

fn store(path: &Path, body: &[u8]) -> io::Result<()> {
    if path.is_symlink() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    atomic_write(
        path,
        &WriteOptions {
            mode: Some(0o600),
            create_mode: Some(0o600),
            ..Default::default()
        },
        |f| f.write_all(body),
    )
}

fn read(path: &Path) -> io::Result<String> {
    if path.is_symlink() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(fs::read_to_string(path)?
        .trim_start_matches('\u{feff}')
        .trim()
        .to_owned())
}

pub fn clean_targets(items: &[Value]) -> Vec<Value> {
    items
        .iter()
        .filter_map(|v| {
            let home = v["home"].as_str().filter(|s| !s.is_empty())?;
            let pid = u32::try_from(v["pid"].as_u64()?).ok().filter(|p| *p > 0)?;
            let mut row = json!({"home":home,"pid":pid});
            if v["wait_only"] == true {
                row["wait_only"] = json!(true);
            }
            Some(row)
        })
        .collect()
}

impl Gate {
    pub fn new(log_dir: &Path, action: &str) -> Option<Self> {
        let id = action.trim();
        valid(id).then(|| Self {
            dir: log_dir.to_owned(),
            id: id.into(),
        })
    }

    pub fn gate_path(&self) -> PathBuf {
        self.dir.join(format!(".update-gate-{}", self.id))
    }
    pub fn targets_path(&self) -> PathBuf {
        self.dir.join(format!(".update-targets-{}.json", self.id))
    }
    pub fn cancelled_action_path(&self) -> PathBuf {
        self.dir.join(format!("{PREFIX}{}.json", self.id))
    }

    fn lock(&self) -> io::Result<Guard> {
        if self.dir.is_symlink() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        fs::create_dir_all(&self.dir)?;
        let lock = self.gate_path().with_extension("lock");
        let start = Instant::now();
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        loop {
            match builder.create(&lock) {
                Ok(()) => return Ok(Guard(lock)),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    if start.elapsed() >= Duration::from_secs(5) {
                        return Err(io::ErrorKind::TimedOut.into());
                    }
                    thread::sleep(Duration::from_millis(5));
                }
                Err(e) => return Err(e),
            }
        }
    }

    pub fn read_gate_state(&self) -> io::Result<Option<State>> {
        let body = match read(&self.gate_path()) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            result => result?,
        };
        match body.as_str() {
            "cancel" => Ok(Some(State::Cancel)),
            "forced" => Ok(Some(State::Forced)),
            "committed" => Ok(Some(State::Committed)),
            _ => Err(io::ErrorKind::InvalidData.into()),
        }
    }

    fn claim(&self, desired: State) -> io::Result<State> {
        let _lock = self.lock()?;
        let prior = self.read_gate_state()?;
        if let Some(state) = prior {
            if state != State::Forced || desired != State::Committed {
                return Ok(state);
            }
        }
        store(&self.gate_path(), desired.text().as_bytes())?;
        Ok(prior.unwrap_or(desired))
    }

    pub fn request_cancel(&self) -> io::Result<bool> {
        Ok(self.claim(State::Cancel)? == State::Cancel)
    }
    pub fn claim_force(&self) -> io::Result<bool> {
        Ok(self.claim(State::Forced)? == State::Forced)
    }
    pub fn claim_commit(&self) -> io::Result<bool> {
        Ok(self.claim(State::Committed)? != State::Cancel)
    }
    pub fn claim_windows_pause(&self) -> io::Result<State> {
        self.claim(State::Committed)
    }
    pub fn is_cancel_requested(&self) -> io::Result<bool> {
        Ok(self.read_gate_state()? == Some(State::Cancel))
    }

    pub fn record_pause_targets(&self, items: &[Value]) -> io::Result<()> {
        let _lock = self.lock()?;
        store(
            &self.targets_path(),
            &serde_json::to_vec(&clean_targets(items))?,
        )
    }

    pub fn read_pause_targets(&self) -> Vec<Value> {
        let rows = read(&self.targets_path())
            .ok()
            .and_then(|s| serde_json::from_str::<Vec<Value>>(&s).ok())
            .unwrap_or_default();
        clean_targets(&rows)
    }

    pub fn clear_gate(&self) -> io::Result<()> {
        let _lock = self.lock()?;
        for path in [self.targets_path(), self.gate_path()] {
            match fs::remove_file(path) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                r => r?,
            }
        }
        Ok(())
    }

    pub fn read_cancelled_action_state(&self) -> Option<&'static str> {
        let v: Value = serde_json::from_str(&read(&self.cancelled_action_path()).ok()?).ok()?;
        if v["action_id"] != self.id {
            return None;
        }
        match v["state"].as_str()? {
            "cancelling" => Some("cancelling"),
            "cancelled" => Some("cancelled"),
            _ => None,
        }
    }

    pub fn record_cancelled_action(&self, finished: bool) -> io::Result<()> {
        let _lock = self.lock()?;
        if !finished && self.read_cancelled_action_state() == Some("cancelled") {
            return Ok(());
        }
        let state = if finished { "cancelled" } else { "cancelling" };
        store(
            &self.cancelled_action_path(),
            &serde_json::to_vec(&json!({"action_id":self.id,"state":state}))?,
        )?;
        let mut files = Vec::new();
        for item in fs::read_dir(&self.dir)?.flatten() {
            if item
                .file_name()
                .to_str()
                .and_then(|s| s.strip_prefix(PREFIX))
                .and_then(|s| s.strip_suffix(".json"))
                .is_some_and(valid)
                && item.file_type().is_ok_and(|m| m.is_file())
            {
                if let Ok(time) = item.metadata().and_then(|m| m.modified()) {
                    files.push((time, item.path()));
                }
            }
        }
        files.sort();
        let stale = files.len().saturating_sub(CANCELLED_ACTIONS_LIMIT);
        for (_, path) in files.into_iter().take(stale) {
            let _ = fs::remove_file(path);
        }
        Ok(())
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("AMATERAS_ACTION_ID", InputType::Text, None)]
};

crate::native::failure::named! {
    CancelGateError: ["OSError", "Exception"],
}

crate::native::patterns::compiled!(ACTION_ID_PATTERN, r#"\A(?:^[A-Za-z0-9_-]{8,128}$)\z"#);

crate::native::inputs::fields! {
    @module runtime_inputs;
    Raw {
        action_id,
        state,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_claim_wins_and_force_promotes_only_to_commit() {
        let dir = std::env::temp_dir().join(format!("amateras-gate-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        assert!(Gate::new(&dir, "../escape").is_none());
        let g = Gate::new(&dir, "action_123").unwrap();
        assert!(g.request_cancel().unwrap());
        assert!(!g.claim_commit().unwrap());
        g.clear_gate().unwrap();
        assert!(g.claim_force().unwrap());
        assert!(!g.request_cancel().unwrap());
        assert_eq!(g.claim_windows_pause().unwrap(), State::Forced);
        assert!(!g.claim_force().unwrap());
        assert!(g.claim_commit().unwrap());
        g.record_cancelled_action(true).unwrap();
        g.record_cancelled_action(false).unwrap();
        assert_eq!(g.read_cancelled_action_state(), Some("cancelled"));
        fs::remove_dir_all(dir).unwrap();
    }
}
