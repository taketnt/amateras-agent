//! Plugin idle scheduling with explicit per-run approval. No callback or thread is started here.
use crate::cron::jobs_time::{parse_iso, utc_iso};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

pub const MIN_INTERVAL_HOURS: f64 = 1.;
pub const SHUTDOWN_JOIN_SECONDS: f64 = 4.;

#[derive(Clone, Debug)]
pub struct IdleTaskSpec {
    pub plugin_id: String,
    pub name: String,
    pub interval_hours: f64,
    pub min_idle_hours: f64,
    pub first_run: String,
}

pub fn build_idle_task_spec(
    plugin: &str,
    name: &str,
    hours: f64,
    idle: f64,
    first: &str,
) -> Result<IdleTaskSpec, &'static str> {
    let valid = |s: &str| {
        (1..=64).contains(&s.len())
            && s.as_bytes()[0].is_ascii_alphanumeric()
            && s.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
    };
    if !valid(name)
        || plugin.is_empty()
        || plugin.starts_with('.')
        || plugin.ends_with([' ', '.'])
        || plugin.contains([':', '/', '\\'])
        || plugin.chars().any(char::is_control)
    {
        return Err("invalid plugin or task name");
    }
    if !hours.is_finite() || !idle.is_finite() || !matches!(first, "defer" | "immediate") {
        return Err("invalid idle task schedule");
    }
    Ok(IdleTaskSpec {
        plugin_id: plugin.into(),
        name: name.into(),
        interval_hours: hours.max(MIN_INTERVAL_HOURS),
        min_idle_hours: idle.max(0.),
        first_run: first.into(),
    })
}

impl IdleTaskSpec {
    pub fn state_path(&self, plugin_data_dir: &Path) -> PathBuf {
        plugin_data_dir
            .join("idle-tasks")
            .join(format!("{}.json", self.name))
    }

    pub fn load_state(&self, raw: Option<&str>) -> Result<Value, &'static str> {
        let mut state = json!({"plugin":self.plugin_id,"task":self.name,"last_run_at":null,"run_count":0,"paused":false,
            "last_summary":null,"last_status":null,"last_error":null,"last_run_duration_seconds":null,"interval_hours":null});
        if let Some(text) = raw {
            let doc: Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))
                .map_err(|_| "unreadable idle state")?;
            for (key, v) in doc.as_object().ok_or("invalid idle state")? {
                if state.get(key).is_some() {
                    state[key] = v.clone();
                }
            }
        }
        if state["plugin"] != self.plugin_id
            || state["task"] != self.name
            || !state["paused"].is_boolean()
            || !state["run_count"].is_u64()
        {
            return Err("idle task identity mismatch");
        }
        Ok(state)
    }
}

fn last_time(state: &Value) -> Option<f64> {
    let s = state["last_run_at"].as_str()?;
    parse_iso(s).or_else(|| parse_iso(&format!("{s}Z")))
}

pub fn next_due(state: &Value) -> Option<String> {
    let next = last_time(state)? + 3600. * state["interval_hours"].as_f64()?;
    let text = utc_iso(next.floor());
    (!text.is_empty()).then_some(text)
}

#[derive(Debug, PartialEq)]
pub enum Due {
    Wait,
    Seed(Value),
    Ready,
}

pub fn due(spec: &IdleTaskSpec, state: &Value, now: f64, idle_seconds: f64) -> Due {
    if state["paused"] != false
        || state["plugin"] != spec.plugin_id
        || state["task"] != spec.name
        || !idle_seconds.is_finite()
        || idle_seconds < spec.min_idle_hours * 3600.
        || utc_iso(now).is_empty()
    {
        return Due::Wait;
    }
    if state["last_run_at"].is_null() && spec.first_run == "immediate" {
        return Due::Ready;
    }
    if let Some(last) = last_time(state) {
        if now - last >= spec.interval_hours * 3600. {
            Due::Ready
        } else {
            Due::Wait
        }
    } else {
        let mut seeded = state.clone();
        seeded["last_run_at"] = json!(utc_iso(now));
        seeded["interval_hours"] = json!(spec.interval_hours);
        seeded["last_summary"] = json!("deferred first run: runs after one interval");
        Due::Seed(seeded)
    }
}

#[derive(Debug)]
pub struct IdleTaskRun {
    pub name: String,
    pub idle_for_seconds: f64,
    pub last_run_at: Option<String>,
    pub run_count: u64,
    pub started_at: f64,
}

pub trait LocalStore {
    /// The lease must bind the canonical profile and plugin data directory.
    type Lease;
    fn acquire(&self, profile: &Path, spec: &IdleTaskSpec) -> Result<Self::Lease, &'static str>;
    fn read(&self, lease: &Self::Lease) -> Result<Option<String>, &'static str>;
    fn approve(&self, lease: &Self::Lease, spec: &IdleTaskSpec, run: &IdleTaskRun) -> bool;
    fn replace(
        &self,
        lease: &Self::Lease,
        expected: Option<&str>,
        state: &Value,
    ) -> Result<(), &'static str>;
}

struct Pending<L> {
    lease: L,
    spec: IdleTaskSpec,
    run: IdleTaskRun,
}

pub struct IdleTaskFence<L> {
    profile: PathBuf,
    closed: bool,
    pending: BTreeMap<(String, String), Pending<L>>,
}

impl<L> IdleTaskFence<L> {
    pub fn new(profile: &Path) -> Self {
        Self {
            profile: profile.into(),
            closed: false,
            pending: BTreeMap::new(),
        }
    }

    pub fn close(&mut self) -> bool {
        self.closed = true;
        self.pending.is_empty()
    }

    pub fn begin(
        &mut self,
        host: &impl LocalStore<Lease = L>,
        profile: &Path,
        spec: &IdleTaskSpec,
        idle: f64,
        now: f64,
    ) -> Result<Option<&IdleTaskRun>, &'static str> {
        let key = (spec.plugin_id.clone(), spec.name.clone());
        if self.closed
            || !profile.is_absolute()
            || profile != self.profile
            || self.pending.contains_key(&key)
            || !idle.is_finite()
            || idle < spec.min_idle_hours * 3600.
        {
            return Ok(None);
        }
        let spec = build_idle_task_spec(
            &spec.plugin_id,
            &spec.name,
            spec.interval_hours,
            spec.min_idle_hours,
            &spec.first_run,
        )?;
        let lease = host.acquire(profile, &spec)?;
        let raw = host.read(&lease)?;
        let state = spec.load_state(raw.as_deref())?;
        match due(&spec, &state, now, idle) {
            Due::Wait => return Ok(None),
            Due::Seed(seed) => {
                host.replace(&lease, raw.as_deref(), &seed)?;
                return Ok(None);
            }
            Due::Ready => {}
        }
        let run = IdleTaskRun {
            name: spec.name.clone(),
            idle_for_seconds: idle,
            last_run_at: state["last_run_at"].as_str().map(str::to_owned),
            run_count: state["run_count"].as_u64().unwrap_or_default(),
            started_at: now,
        };
        if !host.approve(&lease, &spec, &run) {
            return Err("idle task not authorized");
        }
        let pending = self
            .pending
            .entry(key)
            .or_insert(Pending { lease, spec, run });
        Ok(Some(&pending.run))
    }

    /// Accept only a sanitized public summary or error message. A concurrent pause is preserved.
    pub fn finish(
        &mut self,
        host: &impl LocalStore<Lease = L>,
        plugin: &str,
        name: &str,
        started_at: f64,
        duration: f64,
        outcome: Result<&str, &str>,
    ) -> Result<bool, &'static str> {
        let key = (plugin.to_owned(), name.to_owned());
        if self
            .pending
            .get(&key)
            .is_none_or(|p| p.run.started_at != started_at)
        {
            return Ok(false);
        }
        let Some(p) = self.pending.remove(&key) else {
            return Ok(false);
        };
        if self.closed || !duration.is_finite() || duration < 0. {
            return Ok(false);
        }
        let raw = host.read(&p.lease)?;
        let mut state = p.spec.load_state(raw.as_deref())?;
        if state["run_count"].as_u64() != Some(p.run.run_count)
            || state["last_run_at"].as_str() != p.run.last_run_at.as_deref()
        {
            return Ok(false);
        }
        state["last_run_at"] = json!(utc_iso(p.run.started_at));
        state["interval_hours"] = json!(p.spec.interval_hours);
        state["last_run_duration_seconds"] = json!((duration * 1000.).round() / 1000.);
        state["run_count"] = json!(p
            .run
            .run_count
            .checked_add(1)
            .ok_or("idle task counter overflow")?);
        state["last_status"] = json!(if outcome.is_ok() { "ok" } else { "error" });
        state["last_summary"] = json!(outcome
            .ok()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.chars().take(2000).collect::<String>()));
        state["last_error"] = json!(outcome
            .err()
            .map(|s| s.chars().take(500).collect::<String>()));
        host.replace(&p.lease, raw.as_deref(), &state)?;
        Ok(true)
    }
}

crate::native::patterns::compiled!(NAME_PATTERN, r#"^[a-z0-9][a-z0-9_-]{0,63}$"#);

crate::native::inputs::fields! {
    @module result_inputs;
    State {
        interval_hours,
        last_run_at,
        plugin,
    }
}

pub const SUMMARY_MAX_CHARS: usize = 2000;

crate::native::inputs::required! {
    Fresh {
        run_count,
    }
    State {
        last_run_at,
        paused,
        run_count,
        task,
    }
}

crate::native::inputs::assign! {
    State {
        set_interval_hours ["interval_hours"],
        set_paused ["paused"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_observation_seeds_without_starting() {
        let spec = build_idle_task_spec("p", "task", 0., -1., "defer").unwrap();
        assert_eq!(spec.interval_hours, 1.);
        let state = spec.load_state(None).unwrap();
        let Due::Seed(mut s) = due(&spec, &state, 0., 1.) else {
            panic!()
        };
        assert_eq!(due(&spec, &s, 3599., 1.), Due::Wait);
        assert_eq!(due(&spec, &s, 3600., 1.), Due::Ready);
        s["paused"] = json!(true);
        assert_eq!(due(&spec, &s, 3600., 1.), Due::Wait);
        assert!(build_idle_task_spec("p", "../x", 1., 0., "immediate").is_err());
    }
}
