pub use super::scheduler_tick::{tick, TickError, TickOptions, TickRuntime};
use super::constants::is_recurring;
use super::env_settings::{cron_env_setting, Environment};
use super::jobs_time::{now_epoch, parse_aware};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub fn job_route_pinned(job: &Value) -> bool {
    ["provider", "model", "base_url"].iter().any(|k| {
        job[*k].as_str().is_some_and(|s| !s.trim().is_empty())
    })
}

pub fn cron_inactivity_seconds(scope: Environment<'_>) -> f64 {
    cron_env_setting(scope, "AMATERAS_CRON_TIMEOUT", "").trim().parse().unwrap_or(600.0)
}

pub fn inflight_min_allowance_minutes(scope: Environment<'_>, config: &Value) -> f64 {
    let raw = &config["cron"]["inflight_max_minutes"];
    raw.as_f64().or_else(|| raw.as_str()?.trim().parse().ok())
        .filter(|n| *n > 0.0)
        .or_else(|| cron_env_setting(scope, "AMATERAS_CRON_INFLIGHT_MAX_MINUTES", "")
            .trim().parse().ok().filter(|n| *n > 0.0))
        .unwrap_or(30.0)
}

pub fn failure_streak_nudge(job: &Value, config: &Value) -> String {
    let raw = &config["cron"]["failure_nudge_threshold"];
    let threshold = raw.as_i64().or_else(|| raw.as_str()?.parse().ok()).unwrap_or(3);
    let streak = job["failure_streak"].as_i64().unwrap_or_default().saturating_add(1);
    if !is_recurring(job) || threshold <= 0 || streak < threshold {
        return String::new();
    }
    let name = ["name","id"].into_iter().filter_map(|k| job[k].as_str())
        .find(|s| !s.is_empty()).unwrap_or("this job");
    format!("\nThis job has failed {streak} runs in a row — worth a review. Fix its prompt/config, or pause it with \u{60}amateras cron pause {name}\u{60} (resume/remove also available) to stop the noise.")
}

pub fn repeat_alert_withheld(incident: &Value, hours: f64, now: f64) -> bool {
    hours > 0.0 && incident["alerted_at"].as_str().and_then(parse_aware)
        .is_some_and(|last| now - last < hours * 3600.0)
}

pub fn row_belongs_to_claim(row: &Value, started: f64) -> bool {
    row["claimed_at"].as_str().and_then(parse_aware).is_some_and(|t| t >= started)
}

type Key = (PathBuf, String);
struct Running {
    token: Arc<()>,
    started: f64,
    restart_safe: bool,
    wedged: bool,
}

#[derive(Default)]
pub struct RunningJobs {
    entries: Mutex<HashMap<Key, Running>>,
}

pub struct Registration<'a> {
    registry: &'a RunningJobs,
    key: Key,
    token: Arc<()>,
}

fn key(home: &Path, id: &str) -> Key {
    (home.canonicalize().unwrap_or_else(|_| home.to_path_buf()), id.into())
}

impl RunningJobs {
    pub fn try_register_running_job(&self, home: &Path, id: &str, admitted: bool) -> Option<Registration<'_>> {
        if !admitted { return None }
        let key = key(home, id);
        let mut entries = self.entries.lock().unwrap();
        if entries.contains_key(&key) { return None }
        let token = Arc::new(());
        entries.insert(key.clone(), Running {
            token: token.clone(), started: now_epoch(), restart_safe: false, wedged: false,
        });
        Some(Registration { registry: self, key, token })
    }

    pub fn is_job_running(&self, home: &Path, id: &str) -> bool {
        self.entries.lock().unwrap().contains_key(&key(home, id))
    }

    pub fn get_running_job_ids(&self, home: &Path) -> HashSet<String> {
        let root = key(home, "").0;
        self.entries.lock().unwrap().keys()
            .filter(|(dir, _)| *dir == root).map(|(_, id)| id.clone()).collect()
    }

    pub fn get_restart_wait_cron_counts(&self) -> Value {
        let entries = self.entries.lock().unwrap();
        let wedged = entries.values().filter(|r| r.wedged).count();
        let safe = entries.values().filter(|r| r.restart_safe && !r.wedged).count();
        json!({"awaitable":entries.len()-wedged-safe, "restart_safe":safe, "wedged":wedged})
    }

    pub fn release_before(&self, home: &Path, id: &str, cutoff: f64) -> bool {
        let k = key(home, id);
        let mut entries = self.entries.lock().unwrap();
        if entries.get(&k).is_some_and(|r| r.started < cutoff) {
            entries.remove(&k);
            return true;
        }
        false
    }
}

impl Registration<'_> {
    pub fn note_restart_safe_waiter(&self, safe: bool, wedged: bool) {
        let mut entries = self.registry.entries.lock().unwrap();
        if let Some(r) = entries.get_mut(&self.key).filter(|r| Arc::ptr_eq(&r.token, &self.token)) {
            r.restart_safe = safe;
            r.wedged = wedged;
        }
    }
}

impl Drop for Registration<'_> {
    fn drop(&mut self) {
        let mut entries = self.registry.entries.lock().unwrap();
        if entries.get(&self.key).is_some_and(|r| Arc::ptr_eq(&r.token, &self.token)) {
            entries.remove(&self.key);
        }
    }
}

use super::{
    cancellation::{clear_cancel, CancelRequest},
    delivery_queue::DeliveryQueue,
    execution_identity::with_cron_execution,
    executions::{Execution, Ledger},
    job_definition::JobStore,
    jobs_normalize::truthy,
    monitor::{check_monitor, commit_staged_monitor_state, job_has_monitor, MonitorSource, Observation},
    scheduler_bookkeeping::{fail_empty_response, finish_completed_run, finish_interrupted_run, Bookkeeping, RunOutcome},
    scheduler_delivery::{delivery_lane_value, DeliveryHost, SchedulerDelivery},
    scheduler_failure_copy::{blocked_config_notice, generic_failure_notice},
    scheduler_preflight::{BLOCKED_CONFIG_MARKER, BLOCKED_CONFIG_SILENT_MARKER},
    scheduler_pregate::{owner_prepared, run_pre_agent_gates, GateResult, Gates},
    scheduler_turn_verdict::cron_failure_marker_error,
    unreachable_retry::{retry_enabled, will_retry},
};

pub const SILENT_MARKER: &str = "[SILENT]";

#[derive(Default)]
pub struct JobResult {
    pub output: String,
    pub final_response: String,
    pub error: Option<String>,
}

impl JobResult {
    fn silent() -> Self {
        Self { output: "Agent run suppressed".into(), final_response: SILENT_MARKER.into(), error: None }
    }
    fn failed(error: String) -> Self {
        Self { output: error.clone(), error: Some(error), ..Self::default() }
    }
}

/// The host owns the job file and agent runtime. Its Bookkeeping implementation
/// must use the same ledger database as the runner. Never hold a DB transaction
/// while waiting on the agent or an adapter.
pub trait RunHost: JobStore + MonitorSource + Bookkeeping {
    fn claim_dispatch(&self, job: &Value) -> Result<bool, String>;
    fn check_config_and_payload(&self, job: &Value) -> Result<(), String>;
    fn run_prerun_script(&self, job: &Value) -> Result<(bool, String), String>;
    fn publish_monitor(&self, id: &str, output: &str) -> std::io::Result<()>;
    fn execute(&self, job: &mut Value, prepared: &Value, extra: Option<&str>, cancel: &CancelRequest<'_>) -> JobResult;
    fn save_output(&self, id: &str, output: &str) -> Result<(), String>;
    fn interrupted(&self, execution_id: &str) -> bool;
    fn is_silent(&self, response: &str) -> bool;
    fn resolve_incidents(&self, job: &Value);
    fn failure_incident(&self, job: &Value, error: &str, declared: bool) -> (bool, Option<String>);
    /// Return a user-safe summary, including any active quota hold.
    fn summarize_failure(&self, job: &Value, error: &str) -> String;
}

struct PreAgent<'a, H> {
    host: &'a H,
    cancel: &'a CancelRequest<'a>,
}

impl<H: RunHost> Gates for PreAgent<'_, H> {
    fn check_config_and_payload(&mut self, job: &Value) -> Result<(), String> {
        self.host.check_config_and_payload(job)
    }
    fn monitor(&mut self, job: &Value) -> Result<GateResult, String> {
        if !job_has_monitor(job) {
            return Ok(GateResult::Ready(json!({})));
        }
        let Some(observed) = check_monitor(job, self.host)? else {
            return Ok(GateResult::Silent);
        };
        Ok(GateResult::Ready(json!({
            "monitor_context":observed.context_block,
            "monitor_state":{"hash":observed.hash,"baseline":observed.baseline,"output":observed.output}
        })))
    }
    fn commit(&mut self, job: &Value, state: &Value, owner: Option<&str>) -> Result<bool, String> {
        let id = job["id"].as_str().ok_or("missing job id")?;
        if job["fire_claim"]["by"].as_str() != owner {
            return Ok(false);
        }
        let staged = Observation {
            hash: state["hash"].as_str().ok_or("missing monitor hash")?.into(),
            baseline: state["baseline"].as_str().map(str::to_owned),
            output: state["output"].as_str().ok_or("missing monitor output")?.into(),
            context_block: String::new(),
        };
        let _guard = self.host.lock_jobs(Some(id))?;
        let mut jobs = self.host.load_jobs()?;
        let Some(current) = jobs.iter_mut().find(|j| j["id"] == id) else { return Ok(false) };
        if self.cancel.is_set() || current["fire_claim"]["by"].as_str() != owner
            || !commit_staged_monitor_state(current, &staged, owner, |s| self.host.publish_monitor(id, s)) {
            return Ok(false);
        }
        self.host.save_jobs(&jobs)?;
        Ok(true)
    }
    fn script(&mut self, job: &Value) -> Result<(bool, String), String> {
        if self.cancel.is_set() { return Err(self.cancel.reason().into()) }
        self.host.run_prerun_script(job)
    }
}

fn run_job(host: &impl RunHost, home: &Path, job: &mut Value, extra: Option<&str>, cancel: &CancelRequest<'_>) -> Result<JobResult, String> {
    let data = if truthy(&job["no_agent"]) {
        Value::Null
    } else {
        let mut gates = PreAgent { host, cancel };
        let prepared = owner_prepared(home, job, job["execution_id"].as_str().ok_or("missing execution id")?, extra);
        match run_pre_agent_gates(job, prepared.as_ref(), &mut gates)? {
            GateResult::Ready(v) => {
                if prepared.is_none() && !v["monitor_state"].is_null()
                    && !gates.commit(job, &v["monitor_state"], v["claim_by"].as_str())? {
                    return Ok(JobResult::silent());
                }
                v
            }
            GateResult::Silent => return Ok(JobResult::silent()),
            GateResult::Early(v) => return Err(v["error"].as_str().unwrap_or("pre-agent gate failed").into()),
        }
    };
    if cancel.is_set() { return Err(cancel.reason().into()) }
    Ok(host.execute(job, &data, extra, cancel))
}

fn compose_run_delivery(host: &impl RunHost, run: &mut RunOutcome, response: &str, config: &Value) -> String {
    let job = &run.job;
    let id = job["id"].as_str().unwrap_or_default();
    let name = job["name"].as_str().filter(|n| !n.is_empty()).unwrap_or(id);
    let declared = run.success && !truthy(&job["no_agent"]) && cron_failure_marker_error(response).is_some();
    if declared {
        run.success = false;
        run.error = cron_failure_marker_error(response);
    }
    if run.success {
        host.resolve_incidents(job);
        run.should_deliver = !response.trim().is_empty() && response.trim() != SILENT_MARKER && !host.is_silent(response);
        return response.into();
    }
    let error = run.error.as_deref().unwrap_or_default();
    if !declared {
        if let Some(reason) = error.strip_prefix(BLOCKED_CONFIG_SILENT_MARKER)
            .or_else(|| error.strip_prefix(BLOCKED_CONFIG_MARKER)) {
            run.blocked_config = true;
            run.should_deliver = !error.starts_with(BLOCKED_CONFIG_SILENT_MARKER);
            return blocked_config_notice(name, reason.trim());
        }
    }
    (run.incident_acked, run.failure_incident_id) = host.failure_incident(job, error, declared);
    if run.incident_acked { return String::new() }
    let mut content = if declared {
        generic_failure_notice(name, id, error.trim().trim_end_matches('.'))
    } else {
        host.summarize_failure(job, error)
    };
    content.push_str(&failure_streak_nudge(job, config));
    let retry = (truthy(&job["_model_unreachable"]) || truthy(&job["_session_storage_busy"]))
        && will_retry(job, job["next_run_at"].as_str().and_then(parse_aware), now_epoch(), retry_enabled(config));
    run.should_deliver = !retry && !content.trim().is_empty();
    content
}

fn enqueue_delivery(queue: &mut DeliveryQueue, run: &mut RunOutcome, id: &str, content: &str) -> rusqlite::Result<()> {
    let mut snapshot = run.job.clone();
    if let Some(incident) = &run.failure_incident_id {
        snapshot["_failure_incident_id"] = json!(incident);
    }
    let row = queue.enqueue(id, &snapshot, content, !run.success)?;
    run.job["last_delivery_queued"] = json!({"canonical":{"status":row.status, "execution_id":id}});
    Ok(())
}

fn start_owned_run(ledger: &mut Ledger, job: &Value, id: &str) -> rusqlite::Result<Option<Execution>> {
    match ledger.get_execution(id)? {
        Some(record) if job["id"] == record.job_id && record.status == "claimed" => ledger.mark_execution_running(id),
        _ => Ok(None),
    }
}

fn owns_fire(store: &impl RunHost, id: &str, owner: Option<&str>) -> Result<bool, String> {
    if let Some(owner) = owner {
        return Ok(store.load_jobs()?.iter().any(|j| j["id"] == id && j["fire_claim"]["by"] == owner));
    }
    Ok(true)
}

pub struct JobRunner<'a, H, D> {
    pub home: &'a Path,
    pub running: &'a RunningJobs,
    pub ledger: &'a mut Ledger,
    pub queue: &'a mut DeliveryQueue,
    pub host: &'a H,
    pub delivery: &'a SchedulerDelivery<'a, D>,
    pub has_adapters: bool,
}

impl<H: RunHost, D: DeliveryHost> JobRunner<'_, H, D> {
    /// Run a directly submitted or pre-claimed job. An already running
    /// execution cannot enter this path a second time.
    pub fn run_one_job(&mut self, mut job: Value, extra: Option<&str>, admitted: bool) -> Result<bool, String> {
        let id = job["id"].as_str().filter(|s| !s.is_empty()).ok_or("missing job id")?.to_owned();
        let registry = self.running;
        let Some(_registration) = registry.try_register_running_job(self.home, &id, admitted) else {
            return Ok(false);
        };
        let execution = match job["execution_id"].as_str().filter(|s| !s.is_empty()) {
            Some(value) => value.to_owned(),
            None => self.ledger.create_execution(&id, "direct", job["_scheduled_instant"].as_str())
                .map_err(|e| e.to_string())?.id,
        };
        job["execution_id"] = json!(execution);
        let Some(record) = start_owned_run(self.ledger, &job, &execution).map_err(|e| e.to_string())? else {
            return Ok(true);
        };
        let home = self.home;
        let request = CancelRequest::new(home, &execution);
        let result = with_cron_execution(home, self.delivery.active_profile, &job, &record, || {
            self.run_one_job_body(job.clone(), &record, extra, &request)
        });
        if let Err(message) = &result {
            self.ledger.finish_execution(&execution, false, Some(message), None, false)
                .map_err(|e| format!("{message}: {e}"))?;
        }
        clear_cancel(home, &execution);
        result
    }

    fn run_one_job_body(&mut self, mut job: Value, record: &Execution, extra: Option<&str>, request: &CancelRequest<'_>) -> Result<bool, String> {
        let id = record.job_id.as_str();
        let execution = record.id.as_str();
        let owner = job["fire_claim"]["by"].as_str().map(str::to_owned);
        let host = self.host;
        let lost = |ledger: &mut Ledger| {
            request.finish_lost_execution(ledger, "Fire claim ownership lost before terminal completion.")
                .map(|_| true).map_err(|e| e.to_string())
        };
        if request.is_set() { return lost(self.ledger) }
        if owner.is_some() {
            let _fence = host.lock_jobs(Some(id))?;
            if !owns_fire(host, id, owner.as_deref())? { return lost(self.ledger) }
        }
        if !host.claim_dispatch(&job)? {
            self.ledger.finish_execution(execution, false,
                Some("Dispatch claim rejected; execution was not started."), None, false)
                .map_err(|e| e.to_string())?;
            return Ok(true);
        }
        let result = run_job(host, self.home, &mut job, extra, request).unwrap_or_else(JobResult::failed);
        if request.is_set() || !self.ledger.touch_execution_progress(execution).map_err(|e| e.to_string())? {
            return lost(self.ledger);
        }
        if job["id"] != id || job["execution_id"] != execution {
            return Err("execution identity changed during run".into());
        }
        let removed = host.self_removal_delivery_allowed(id);
        if !removed {
            let _fence = host.lock_jobs(Some(id))?;
            if request.is_set() || !owns_fire(host, id, owner.as_deref())? {
                return lost(self.ledger);
            }
            host.save_output(id, &result.output)?;
        }
        if host.interrupted(execution) {
            finish_interrupted_run(host, id, execution, None)?;
            return Ok(true);
        }
        let mut run = RunOutcome { job, success: result.error.is_none(), error: result.error, ..RunOutcome::default() };
        let content = compose_run_delivery(host, &mut run, &result.final_response, self.delivery.config);
        let mut attempted = false;
        if run.should_deliver {
            let failure = !run.success;
            let lane = delivery_lane_value(&run.job, failure);
            if lane == "origin" {
                let resolved = self.delivery.routes.resolve_delivery_targets(&run.job, failure);
                run.unresolved_origin = resolved.targets.is_empty() && resolved.skipped.is_empty();
            }
            let _fence = host.lock_jobs(Some(id))?;
            if request.is_set() || (!removed && !owns_fire(host, id, owner.as_deref())?)
                || !self.ledger.touch_execution_progress(execution).map_err(|e| e.to_string())? {
                return lost(self.ledger);
            }
            if truthy(&run.job["no_agent"]) {
                attempted = true;
                run.delivery_error = self.delivery.deliver_result(&mut run.job, &content, failure);
            } else if !run.unresolved_origin && lane != "local" {
                enqueue_delivery(self.queue, &mut run, execution, &content).map_err(|e| e.to_string())?;
                attempted = true;
            }
        }
        fail_empty_response(&mut run, &result.final_response);
        if request.is_set() && (!attempted || run.delivery_error.is_some()) {
            return lost(self.ledger);
        }
        if host.interrupted(execution) {
            finish_interrupted_run(host, id, execution, run.delivery_error.as_deref())?;
            return Ok(true);
        }
        finish_completed_run(host, &mut run, owner.as_deref(), execution, false, self.has_adapters)
    }
}

#[cfg(test)]
mod run_tests {
    use super::*;
    use rusqlite::Connection;

    #[test]
    fn wrong_job_and_second_start_cannot_take_a_claim() {
        let mut db = Ledger::from_connection(Connection::open_in_memory().unwrap()).unwrap();
        let row = db.create_execution("one", "direct", None).unwrap();
        assert!(start_owned_run(&mut db, &json!({"id":"other"}), &row.id).unwrap().is_none());
        let job = json!({"id":"one"});
        let record = start_owned_run(&mut db, &job, &row.id).unwrap().unwrap();
        assert_eq!(record.status, "running");
        assert!(start_owned_run(&mut db, &job, &row.id).unwrap().is_none());
        let home = Path::new(".");
        with_cron_execution(home, "default", &job, &record, || {
            assert_eq!(crate::cron::execution_identity::current_cron_execution(home, false).unwrap().execution_id, row.id);
        });
        assert!(crate::cron::execution_identity::current_cron_execution(home, false).is_none());
    }

    #[test]
    fn canonical_delivery_is_durable_and_idempotent() {
        let mut queue = DeliveryQueue::from_connection(Connection::open_in_memory().unwrap()).unwrap();
        let mut run = RunOutcome {
            job: json!({"id":"job","execution_id":"one","deliver":"origin"}),
            failure_incident_id: Some("incident".into()),
            should_deliver: true,
            ..RunOutcome::default()
        };
        enqueue_delivery(&mut queue, &mut run, "one", "message").unwrap();
        enqueue_delivery(&mut queue, &mut run, "one", "duplicate").unwrap();
        assert_eq!(run.job["last_delivery_queued"]["canonical"]["status"], "pending");
        assert_eq!(super::super::scheduler_bookkeeping::classify_delivery_outcome(&run, "origin"), "queued");
        let claim = queue.claim_next(None).unwrap().unwrap();
        assert_eq!(claim.execution_id(), "one");
        assert_eq!(claim.content, "message");
        assert!(claim.for_failure);
        assert_eq!(claim.job["_failure_incident_id"], "incident");
        assert!(queue.claim_next(None).unwrap().is_none());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stale_guard_does_not_release_new_owner() {
        let registry = RunningJobs::default();
        let root = Path::new(".");
        let first = registry.try_register_running_job(root, "x", true).unwrap();
        assert!(registry.try_register_running_job(root, "x", true).is_none());
        assert!(registry.release_before(root, "x", f64::INFINITY));
        let second = registry.try_register_running_job(root, "x", true).unwrap();
        second.note_restart_safe_waiter(true, true);
        drop(first);
        assert!(registry.is_job_running(root, "x"));
        assert_eq!(registry.get_restart_wait_cron_counts(), json!({"awaitable":0,"restart_safe":0,"wedged":1}));
        drop(second);
        assert!(!registry.is_job_running(root, "x"));
    }
}
