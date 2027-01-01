//! Manual gateways only. The host owns runtime snapshots and executes a drain.
use super::run_idle_gates as gates;
use crate::{
    cron::jobs::{is_job_runnable, is_terminal_job, parse_jobs_file},
    persistence::sqlite::workers::_gateway,
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeSet, HashMap},
    fs,
    path::{Path, PathBuf},
};

pub const DEFAULT_IDLE_EXIT_SECONDS: f64 = 600.;
pub const IDLE_EXIT_REASON: &str = "idle_exit";
pub const IDLE_EXIT_STOP_PREFIX: &str = "auto-started gateway idle";

pub fn idle_exit_seconds(config: &Value) -> f64 {
    let v = &config["gateway"]["unmanaged_idle_exit_seconds"];
    v.as_f64()
        .or_else(|| v.as_str()?.trim().parse().ok())
        .filter(|n| n.is_finite())
        .unwrap_or(DEFAULT_IDLE_EXIT_SECONDS)
        .max(0.)
}

#[derive(Default)]
pub struct Snapshot {
    pub running: bool,
    pub draining: bool,
    pub attaching: bool,
    pub active_work: usize,
    pub background: bool,
    pub live_or_failed: BTreeSet<String>,
    pub enabled: BTreeSet<String>,
    pub sessions_only: bool,
    pub homes: BTreeSet<PathBuf>,
    pub authorities: Vec<(String, PathBuf)>,
    pub hosted_room_work: bool,
    pub starting: bool,
    pub cron_running: bool,
    pub kanban_boards: Vec<(String, PathBuf)>,
    /// Host-supplied repository probes for profiles without SQLite handoff columns.
    pub pending_handoffs: HashMap<PathBuf, bool>,
}

fn scheduled(home: &Path) -> Result<bool, String> {
    let path = home.join("cron/jobs.json");
    let raw = match fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e.to_string()),
    };
    let (jobs, _) = parse_jobs_file(&raw)?;
    Ok(jobs
        .iter()
        .any(|j| is_job_runnable(j) && !is_terminal_job(j)))
}

impl Snapshot {
    fn work(&self) -> Result<Option<String>, String> {
        let mut live = self.live_or_failed.clone();
        if !self.sessions_only {
            live.extend(self.enabled.iter().cloned());
        }
        live.remove("local");
        if !live.is_empty() {
            return Ok(Some(format!("messaging {live:?}")));
        }
        for (profile, path) in &self.authorities {
            let db = gates::open(path).map_err(|e| e.to_string())?;
            let pending:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM session_admissions WHERE status IN ('queued','started'))",[],|r|r.get(0)).map_err(|e|e.to_string())?;
            if pending {
                return Ok(Some(format!("admissions pending in {profile}")));
            }
            if _gateway::has_live_worker(&db).map_err(|_| "worker probe failed")? {
                return Ok(Some(format!("managed worker live in {profile}")));
            }
        }
        if self.hosted_room_work {
            return Ok(Some("hosted-room work".into()));
        }
        if self.starting {
            return Ok(Some("profile starting".into()));
        }
        if self.cron_running {
            return Ok(Some("cron job running".into()));
        }
        for home in &self.homes {
            if !self.sessions_only && scheduled(home)? {
                return Ok(Some(format!("cron jobs scheduled in {}", home.display())));
            }
        }
        for (slug, path) in &self.kanban_boards {
            if !path.try_exists().map_err(|e| e.to_string())? {
                continue;
            }
            let db = gates::open(path).map_err(|e| e.to_string())?;
            let due:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM tasks WHERE status IN ('scheduled','ready','running','review'))",[],|r|r.get(0)).map_err(|e|e.to_string())?;
            if due {
                return Ok(Some(format!("kanban work on board {slug}")));
            }
        }
        for home in &self.homes {
            let label = if gates::profile_has_active_heartbeat(home) {
                "heartbeat"
            } else if gates::profile_has_active_loop(home) {
                "loop"
            } else if self
                .pending_handoffs
                .get(home)
                .copied()
                .unwrap_or_else(|| gates::profile_has_pending_handoff(home))
            {
                "handoff"
            } else {
                continue;
            };
            return Ok(Some(format!("active {label} in {}", home.display())));
        }
        Ok(None)
    }
}

pub struct IdleExit {
    pub interval: f64,
    clients: usize,
    last_activity: f64,
    idle_since: Option<f64>,
    planned: bool,
}
impl IdleExit {
    pub fn arm(supervisor: &str, config: &Value, now: f64) -> Option<Self> {
        let window = idle_exit_seconds(config);
        if supervisor != "manual" || window <= 0. || !now.is_finite() {
            return None;
        }
        Some(Self {
            interval: (window / 4.).clamp(0.5, 30.),
            clients: 0,
            last_activity: now,
            idle_since: None,
            planned: false,
        })
    }
    pub fn note_client_activity(&mut self, now: f64) {
        self.last_activity = now;
        self.idle_since = None;
    }
    pub fn attached_client(&mut self, attached: bool, now: f64) {
        self.clients = if attached {
            self.clients.saturating_add(1)
        } else {
            self.clients.saturating_sub(1)
        };
        self.note_client_activity(now);
    }
    pub fn busy_reason(
        &self,
        s: &Snapshot,
        now: f64,
        window: f64,
        count_clients: bool,
    ) -> Option<String> {
        if count_clients && self.clients > 0 {
            return Some(format!("{} client(s) attached", self.clients));
        }
        if s.attaching {
            return Some("client attaching".into());
        }
        let quiet = now - self.last_activity;
        if count_clients && (!quiet.is_finite() || quiet < window) {
            return Some(format!("client activity {quiet:.0}s ago"));
        }
        if s.draining || !s.running {
            return Some("already stopping".into());
        }
        if s.active_work > 0 {
            return Some("agent work in flight".into());
        }
        if s.background {
            return Some("background work in flight".into());
        }
        s.work()
            .unwrap_or_else(|e| Some(format!("idle probe failed ({e})")))
    }
    pub fn poll(
        &mut self,
        config: &Value,
        now: f64,
        restart: Option<&str>,
        mut sample: impl FnMut() -> Snapshot,
    ) -> Option<Value> {
        let window = idle_exit_seconds(config);
        if self.planned || window <= 0. || !now.is_finite() {
            self.idle_since = None;
            return None;
        }
        let restart = restart.filter(|r| !r.is_empty());
        let busy = |this: &Self, s: &Snapshot| {
            this.busy_reason(s, now, window, restart.is_none())
                .is_some()
        };
        if busy(self, &sample()) {
            self.idle_since = None;
            return None;
        }
        if restart.is_none()
            && window > self.interval
            && now - *self.idle_since.get_or_insert(now) < self.interval
        {
            return None;
        }
        if busy(self, &sample()) {
            self.idle_since = None;
            return None;
        }
        self.planned = true;
        let reason = match restart {
            Some(rev) => format!("{IDLE_EXIT_STOP_PREFIX}; restarting to load {rev}"),
            None => format!(
                "{IDLE_EXIT_STOP_PREFIX} for {window:.0}s (gateway.unmanaged_idle_exit_seconds)"
            ),
        };
        Some(
            json!({"state":"draining","capabilities":[],"drain_reason":IDLE_EXIT_REASON,"exit_reason":reason}),
        )
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Status {
        current_tasks,
        leased_rooms,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Meta {
        slug,
    }
    Section {
        unmanaged_idle_exit_seconds,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Status {
        current_tasks_or_leased_rooms ["current_tasks", "leased_rooms"],
    }
}

crate::native::inputs::checks! {
    Status {
        has_current_tasks ["current_tasks"] truthy,
        has_leased_rooms ["leased_rooms"] truthy,
    }
}
