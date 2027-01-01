//! Dependency rebuild state. Only an explicitly authorized local host can rebuild.
use serde_json::{json, Value};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

pub fn record_path(state: &Path) -> PathBuf {
    state.join("plugin-deps-rebuild.json")
}

pub fn read_record(state: &Path) -> Value {
    fs::read_to_string(record_path(state))
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(s.trim_start_matches('\u{feff}')).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}))
}

pub fn in_backoff(record: &Value, now: f64) -> bool {
    let n = record["failures"].as_u64().unwrap_or(1).clamp(1, 32);
    let window = (3600u64 << (n - 1)).min(7 * 24 * 3600);
    record["state"] == "failed" && now - record["at"].as_f64().unwrap_or(0.0) < window as f64
}

fn save(state: &Path, doc: &Value) -> io::Result<()> {
    let tmp = state.join(format!("plugin-deps-rebuild.{}.tmp", std::process::id()));
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&tmp)?;
    let result = (|| {
        file.write_all(doc.to_string().as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, record_path(state))
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

pub struct Environment {
    pub sealed: bool,
    pub needs_packages: bool,
    pub current: bool,
    pub allowed: bool,
}

pub fn step(env: &Environment, record: &Value, now: f64) -> Value {
    let skip = if !env.sealed {
        "not a sealed payload"
    } else if !env.needs_packages {
        "no enabled plugin needs packages"
    } else if env.current {
        "current"
    } else if !env.allowed {
        "lazy-installs-disabled"
    } else if in_backoff(record, now) {
        return json!({"ok":true,"owed":true,"skipped":"backoff","error":record["error"]});
    } else {
        return json!({"ok":true,"owed":true,"confirmation_required":true});
    };
    json!({"ok":true,"skipped":skip})
}

pub trait LocalRebuild {
    type Claim;
    fn claim(&mut self, path: &Path) -> io::Result<Option<Self::Claim>>;
    fn inspect(&self) -> Environment;
    fn rebuild_authorized(&mut self) -> io::Result<()>;
}

pub fn rebuild(host: &mut impl LocalRebuild, state: &Path, now: f64) -> io::Result<Value> {
    if !now.is_finite() {
        return Err(io::Error::other("invalid rebuild time"));
    }
    let Some(_claim) = host.claim(&state.join("locks/plugin-deps-rebuild.lock"))? else {
        return Ok(json!({"ok":true,"skipped":"in-flight"}));
    };
    let record = read_record(state);
    let plan = step(&host.inspect(), &record, now);
    if plan["confirmation_required"] != true {
        return Ok(plan);
    }
    let failure = match host.rebuild_authorized() {
        Ok(()) if host.inspect().current => None,
        Ok(()) => Some("dependency state still outdated"),
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => return Err(e),
        Err(_) => Some("local dependency rebuild failed"),
    };
    let doc = match failure {
        Some(reason) => json!({"state":"failed","at":now,"error":reason,
            "failures":record["failures"].as_u64().unwrap_or(0).saturating_add(1)}),
        None => json!({"state":"done","at":now}),
    };
    save(state, &doc)?;
    Ok(json!({"ok":failure.is_none(),"error":failure}))
}

#[test]
fn retry_delay_caps_at_one_week() {
    let r = json!({"state":"failed","at":100,"failures":200});
    assert!(in_backoff(&r, 100.0 + 604799.0));
    assert!(!in_backoff(&r, 100.0 + 604800.0));
    assert!(!in_backoff(&json!({"state":"done"}), 0.0));
}

crate::native::inputs::fields! {
    @module result_inputs;
    Record {
        at || 0,
        error,
        failures || 1,
        state,
    }
}

pub const RETRY_SECONDS: f64 = 3600.0;
pub const RETRY_MAX_SECONDS: f64 = 7.0 * 24.0 * 3600.0;

crate::native::inputs::checks! {
    Record {
        state_is_not_failed ["state"] ne => "failed",
    }
}
