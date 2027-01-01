use super::constants::is_recurring;
use super::env_settings::{cron_env_setting, Environment};
use super::jobs_time::{now_epoch, parse_aware};
pub use super::scheduler_tick::{tick, TickError, TickOptions, TickRuntime};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub fn job_route_pinned(job: &Value) -> bool {
    ["provider", "model", "base_url"]
        .iter()
        .any(|k| job[*k].as_str().is_some_and(|s| !s.trim().is_empty()))
}

pub fn cron_inactivity_seconds(scope: Environment<'_>) -> f64 {
    cron_env_setting(scope, "AMATERAS_CRON_TIMEOUT", "")
        .trim()
        .parse()
        .unwrap_or(600.0)
}

pub fn inflight_min_allowance_minutes(scope: Environment<'_>, config: &Value) -> f64 {
    let raw = &config["cron"]["inflight_max_minutes"];
    raw.as_f64()
        .or_else(|| raw.as_str()?.trim().parse().ok())
        .filter(|n| *n > 0.0)
        .or_else(|| {
            cron_env_setting(scope, "AMATERAS_CRON_INFLIGHT_MAX_MINUTES", "")
                .trim()
                .parse()
                .ok()
                .filter(|n| *n > 0.0)
        })
        .unwrap_or(30.0)
}

pub fn failure_streak_nudge(job: &Value, config: &Value) -> String {
    let raw = &config["cron"]["failure_nudge_threshold"];
    let threshold = raw
        .as_i64()
        .or_else(|| raw.as_str()?.parse().ok())
        .unwrap_or(3);
    let streak = job["failure_streak"]
        .as_i64()
        .unwrap_or_default()
        .saturating_add(1);
    if !is_recurring(job) || threshold <= 0 || streak < threshold {
        return String::new();
    }
    let name = ["name", "id"]
        .into_iter()
        .filter_map(|k| job[k].as_str())
        .find(|s| !s.is_empty())
        .unwrap_or("this job");
    format!("\nThis job has failed {streak} runs in a row — worth a review. Fix its prompt/config, or pause it with \u{60}amateras cron pause {name}\u{60} (resume/remove also available) to stop the noise.")
}

pub fn repeat_alert_withheld(incident: &Value, hours: f64, now: f64) -> bool {
    hours > 0.0
        && incident["alerted_at"]
            .as_str()
            .and_then(parse_aware)
            .is_some_and(|last| now - last < hours * 3600.0)
}

pub fn row_belongs_to_claim(row: &Value, started: f64) -> bool {
    row["claimed_at"]
        .as_str()
        .and_then(parse_aware)
        .is_some_and(|t| t >= started)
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
    (
        home.canonicalize().unwrap_or_else(|_| home.to_path_buf()),
        id.into(),
    )
}

impl RunningJobs {
    pub fn try_register_running_job(
        &self,
        home: &Path,
        id: &str,
        admitted: bool,
    ) -> Option<Registration<'_>> {
        if !admitted {
            return None;
        }
        let key = key(home, id);
        let mut entries = self.entries.lock().unwrap();
        if entries.contains_key(&key) {
            return None;
        }
        let token = Arc::new(());
        entries.insert(
            key.clone(),
            Running {
                token: token.clone(),
                started: now_epoch(),
                restart_safe: false,
                wedged: false,
            },
        );
        Some(Registration {
            registry: self,
            key,
            token,
        })
    }

    pub fn is_job_running(&self, home: &Path, id: &str) -> bool {
        self.entries.lock().unwrap().contains_key(&key(home, id))
    }

    pub fn get_running_job_ids(&self, home: &Path) -> HashSet<String> {
        let root = key(home, "").0;
        self.entries
            .lock()
            .unwrap()
            .keys()
            .filter(|(dir, _)| *dir == root)
            .map(|(_, id)| id.clone())
            .collect()
    }

    pub fn get_restart_wait_cron_counts(&self) -> Value {
        let entries = self.entries.lock().unwrap();
        let wedged = entries.values().filter(|r| r.wedged).count();
        let safe = entries
            .values()
            .filter(|r| r.restart_safe && !r.wedged)
            .count();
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
        if let Some(r) = entries
            .get_mut(&self.key)
            .filter(|r| Arc::ptr_eq(&r.token, &self.token))
        {
            r.restart_safe = safe;
            r.wedged = wedged;
        }
    }
}

impl Drop for Registration<'_> {
    fn drop(&mut self) {
        let mut entries = self.registry.entries.lock().unwrap();
        if entries
            .get(&self.key)
            .is_some_and(|r| Arc::ptr_eq(&r.token, &self.token))
        {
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
    monitor::{
        check_monitor, commit_staged_monitor_state, job_has_monitor, MonitorSource, Observation,
    },
    scheduler_bookkeeping::{
        fail_empty_response, finish_completed_run, finish_interrupted_run, Bookkeeping, RunOutcome,
    },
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
        Self {
            output: "Agent run suppressed".into(),
            final_response: SILENT_MARKER.into(),
            error: None,
        }
    }
    fn failed(error: String) -> Self {
        Self {
            output: error.clone(),
            error: Some(error),
            ..Self::default()
        }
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
    fn execute(
        &self,
        job: &mut Value,
        prepared: &Value,
        extra: Option<&str>,
        cancel: &CancelRequest<'_>,
    ) -> JobResult;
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
            output: state["output"]
                .as_str()
                .ok_or("missing monitor output")?
                .into(),
            context_block: String::new(),
        };
        let _guard = self.host.lock_jobs(Some(id))?;
        let mut jobs = self.host.load_jobs()?;
        let Some(current) = jobs.iter_mut().find(|j| j["id"] == id) else {
            return Ok(false);
        };
        if self.cancel.is_set()
            || current["fire_claim"]["by"].as_str() != owner
            || !commit_staged_monitor_state(current, &staged, owner, |s| {
                self.host.publish_monitor(id, s)
            })
        {
            return Ok(false);
        }
        self.host.save_jobs(&jobs)?;
        Ok(true)
    }
    fn script(&mut self, job: &Value) -> Result<(bool, String), String> {
        if self.cancel.is_set() {
            return Err(self.cancel.reason().into());
        }
        self.host.run_prerun_script(job)
    }
}

fn run_job(
    host: &impl RunHost,
    home: &Path,
    job: &mut Value,
    extra: Option<&str>,
    cancel: &CancelRequest<'_>,
) -> Result<JobResult, String> {
    let data = if truthy(&job["no_agent"]) {
        Value::Null
    } else {
        let mut gates = PreAgent { host, cancel };
        let prepared = owner_prepared(
            home,
            job,
            job["execution_id"].as_str().ok_or("missing execution id")?,
            extra,
        );
        match run_pre_agent_gates(job, prepared.as_ref(), &mut gates)? {
            GateResult::Ready(v) => {
                if prepared.is_none()
                    && !v["monitor_state"].is_null()
                    && !gates.commit(job, &v["monitor_state"], v["claim_by"].as_str())?
                {
                    return Ok(JobResult::silent());
                }
                v
            }
            GateResult::Silent => return Ok(JobResult::silent()),
            GateResult::Early(v) => {
                return Err(v["error"]
                    .as_str()
                    .unwrap_or("pre-agent gate failed")
                    .into())
            }
        }
    };
    if cancel.is_set() {
        return Err(cancel.reason().into());
    }
    Ok(host.execute(job, &data, extra, cancel))
}

fn compose_run_delivery(
    host: &impl RunHost,
    run: &mut RunOutcome,
    response: &str,
    config: &Value,
) -> String {
    let job = &run.job;
    let id = job["id"].as_str().unwrap_or_default();
    let name = job["name"].as_str().filter(|n| !n.is_empty()).unwrap_or(id);
    let declared =
        run.success && !truthy(&job["no_agent"]) && cron_failure_marker_error(response).is_some();
    if declared {
        run.success = false;
        run.error = cron_failure_marker_error(response);
    }
    if run.success {
        host.resolve_incidents(job);
        run.should_deliver = !response.trim().is_empty()
            && response.trim() != SILENT_MARKER
            && !host.is_silent(response);
        return response.into();
    }
    let error = run.error.as_deref().unwrap_or_default();
    if !declared {
        if let Some(reason) = error
            .strip_prefix(BLOCKED_CONFIG_SILENT_MARKER)
            .or_else(|| error.strip_prefix(BLOCKED_CONFIG_MARKER))
        {
            run.blocked_config = true;
            run.should_deliver = !error.starts_with(BLOCKED_CONFIG_SILENT_MARKER);
            return blocked_config_notice(name, reason.trim());
        }
    }
    (run.incident_acked, run.failure_incident_id) = host.failure_incident(job, error, declared);
    if run.incident_acked {
        return String::new();
    }
    let mut content = if declared {
        generic_failure_notice(name, id, error.trim().trim_end_matches('.'))
    } else {
        host.summarize_failure(job, error)
    };
    content.push_str(&failure_streak_nudge(job, config));
    let retry = (truthy(&job["_model_unreachable"]) || truthy(&job["_session_storage_busy"]))
        && will_retry(
            job,
            job["next_run_at"].as_str().and_then(parse_aware),
            now_epoch(),
            retry_enabled(config),
        );
    run.should_deliver = !retry && !content.trim().is_empty();
    content
}

fn enqueue_delivery(
    queue: &mut DeliveryQueue,
    run: &mut RunOutcome,
    id: &str,
    content: &str,
) -> rusqlite::Result<()> {
    let mut snapshot = run.job.clone();
    if let Some(incident) = &run.failure_incident_id {
        snapshot["_failure_incident_id"] = json!(incident);
    }
    let row = queue.enqueue(id, &snapshot, content, !run.success)?;
    run.job["last_delivery_queued"] = json!({"canonical":{"status":row.status, "execution_id":id}});
    Ok(())
}

fn start_owned_run(
    ledger: &mut Ledger,
    job: &Value,
    id: &str,
) -> rusqlite::Result<Option<Execution>> {
    match ledger.get_execution(id)? {
        Some(record) if job["id"] == record.job_id && record.status == "claimed" => {
            ledger.mark_execution_running(id)
        }
        _ => Ok(None),
    }
}

fn owns_fire(store: &impl RunHost, id: &str, owner: Option<&str>) -> Result<bool, String> {
    if let Some(owner) = owner {
        return Ok(store
            .load_jobs()?
            .iter()
            .any(|j| j["id"] == id && j["fire_claim"]["by"] == owner));
    }
    Ok(true)
}

pub struct JobRunner<'a, H, D> {
    pub home: &'a Path,
    pub running: &'a RunningJobs,
    pub ledger: &'a mut Ledger,
    pub queue: &'a mut DeliveryQueue,
    pub host: &'a H,
    pub delivery: &'a D,
    pub has_adapters: bool,
}

impl<H: RunHost, D: RunDelivery> JobRunner<'_, H, D> {
    /// Run a directly submitted or pre-claimed job. An already running
    /// execution cannot enter this path a second time.
    pub fn run_one_job(
        &mut self,
        mut job: Value,
        extra: Option<&str>,
        admitted: bool,
    ) -> Result<bool, String> {
        let id = job["id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or("missing job id")?
            .to_owned();
        let registry = self.running;
        let Some(_registration) = registry.try_register_running_job(self.home, &id, admitted)
        else {
            return Ok(false);
        };
        let execution = match job["execution_id"].as_str().filter(|s| !s.is_empty()) {
            Some(value) => value.to_owned(),
            None => {
                self.ledger
                    .create_execution(&id, "direct", job["_scheduled_instant"].as_str())
                    .map_err(|e| e.to_string())?
                    .id
            }
        };
        job["execution_id"] = json!(execution);
        let record = match start_owned_run(self.ledger, &job, &execution) {
            Ok(Some(record)) => record,
            Ok(None) => return Ok(true),
            Err(error) => {
                let _ = self
                    .ledger
                    .settle_unstarted_execution(&execution, &id, &error.to_string());
                return Err(error.to_string());
            }
        };
        let home = self.home;
        let request = CancelRequest::new(home, &execution);
        let profile = self.delivery.profile().to_owned();
        let result = with_cron_execution(home, &profile, &job, &record, || {
            self.run_one_job_body(job.clone(), &record, extra, &request)
        });
        if let Err(message) = &result {
            self.ledger
                .finish_execution(&execution, false, Some(message), None, false)
                .map_err(|e| format!("{message}: {e}"))?;
        }
        clear_cancel(home, &execution);
        result
    }

    fn run_one_job_body(
        &mut self,
        mut job: Value,
        record: &Execution,
        extra: Option<&str>,
        request: &CancelRequest<'_>,
    ) -> Result<bool, String> {
        let id = record.job_id.as_str();
        let execution = record.id.as_str();
        let owner = job["fire_claim"]["by"].as_str().map(str::to_owned);
        let host = self.host;
        let lost = |ledger: &mut Ledger| {
            request
                .finish_lost_execution(
                    ledger,
                    "Fire claim ownership lost before terminal completion.",
                )
                .map(|_| true)
                .map_err(|e| e.to_string())
        };
        let dispatched = {
            let _fence = host.lock_jobs(Some(id))?;
            if owner.is_some() && !owns_fire(host, id, owner.as_deref())? {
                return lost(self.ledger);
            }
            host.claim_dispatch(&job)?
        };
        if !dispatched {
            self.ledger
                .finish_execution(
                    execution,
                    false,
                    Some("Dispatch claim rejected; execution was not started."),
                    None,
                    false,
                )
                .map_err(|e| e.to_string())?;
            return Ok(true);
        }
        let cancelled = |ledger: &mut Ledger, snapshot: &Value| {
            super::cancellation::finish_cancelled_run(
                host,
                ledger,
                snapshot,
                request,
                owner.as_deref(),
            )?;
            Ok(true)
        };
        if request.is_set() {
            return cancelled(self.ledger, &job);
        }
        let result = run_job(host, self.home, &mut job, extra, request).unwrap_or_else(|error| {
            let mut failed = JobResult::failed(error.clone());
            failed.output = super::jobs_error_text::sanitize_persisted_error(&error);
            failed
        });
        if request.is_set() {
            return cancelled(self.ledger, &job);
        }
        if !self
            .ledger
            .touch_execution_progress(execution)
            .map_err(|e| e.to_string())?
        {
            return lost(self.ledger);
        }
        if job["id"] != id || job["execution_id"] != execution {
            return Err("execution identity changed during run".into());
        }
        let removed = host.self_removal_delivery_allowed(id);
        if !removed {
            let _fence = host.lock_jobs(Some(id))?;
            if request.is_set() {
                return cancelled(self.ledger, &job);
            }
            if !owns_fire(host, id, owner.as_deref())? {
                return lost(self.ledger);
            }
            host.save_output(id, &result.output)?;
        }
        if host.interrupted(execution) {
            finish_interrupted_run(host, id, execution, None)?;
            return Ok(true);
        }
        let mut run = RunOutcome {
            job,
            success: result.error.is_none(),
            error: result.error,
            ..RunOutcome::default()
        };
        let content = compose_run_delivery(
            host,
            &mut run,
            &result.final_response,
            self.delivery.config(),
        );
        let mut attempted = false;
        if run.should_deliver {
            let failure = !run.success;
            let lane = delivery_lane_value(&run.job, failure);
            if lane == "origin" {
                run.unresolved_origin = self.delivery.origin_unresolved(&run.job, failure);
            }
            let _fence = host.lock_jobs(Some(id))?;
            if request.is_set() {
                return cancelled(self.ledger, &run.job);
            }
            if (!removed && !owns_fire(host, id, owner.as_deref())?)
                || !self
                    .ledger
                    .touch_execution_progress(execution)
                    .map_err(|e| e.to_string())?
            {
                return lost(self.ledger);
            }
            if truthy(&run.job["no_agent"]) {
                attempted = true;
                run.delivery_error = self.delivery.deliver(&mut run.job, &content, failure);
            } else if !run.unresolved_origin && lane != "local" {
                enqueue_delivery(self.queue, &mut run, execution, &content)
                    .map_err(|e| e.to_string())?;
                attempted = true;
            }
        }
        fail_empty_response(&mut run, &result.final_response);
        if request.is_set() && (!attempted || run.delivery_error.is_some()) {
            return cancelled(self.ledger, &run.job);
        }
        if host.interrupted(execution) {
            finish_interrupted_run(host, id, execution, run.delivery_error.as_deref())?;
            return Ok(true);
        }
        finish_completed_run(
            host,
            &mut run,
            owner.as_deref(),
            execution,
            false,
            self.has_adapters,
        )
    }
}

pub trait RunDelivery {
    fn profile(&self) -> &str;
    fn config(&self) -> &Value;
    fn origin_unresolved(&self, job: &Value, failure: bool) -> bool;
    fn deliver(&self, job: &mut Value, content: &str, failure: bool) -> Option<String>;
}

impl<D: DeliveryHost> RunDelivery for SchedulerDelivery<'_, D> {
    fn profile(&self) -> &str {
        self.active_profile
    }
    fn config(&self) -> &Value {
        self.config
    }
    fn origin_unresolved(&self, job: &Value, failure: bool) -> bool {
        let resolved = self.routes.resolve_delivery_targets(job, failure);
        resolved.targets.is_empty() && resolved.skipped.is_empty()
    }
    fn deliver(&self, job: &mut Value, content: &str, failure: bool) -> Option<String> {
        self.deliver_result(job, content, failure)
    }
}

pub use local_runtime::{LocalRuntime, RuntimeBackend};
mod local_runtime {
    use super::*;
    use crate::cron::{
        delivery_outcome::previous_output_delivery_note,
        incidents::Incidents,
        job_definition::{DropGuard, JobSchedule},
        jobs::CronStore,
        jobs_error_text::sanitize_persisted_error,
        jobs_time::utc_iso,
        notepad::Notepad,
        scheduler_bookkeeping::LocalHost,
        scheduler_prompt::{build_job_prompt, job_doc_header, job_skill_names, PromptInputs},
    };
    use std::{cell::RefCell, fs, io};

    /// All model access is supplied by the caller. No default provider is resolved.
    pub trait RuntimeBackend {
        fn validate(&self, job: &Value) -> Result<(), String>;
        fn answer(
            &self,
            job: &Value,
            prompt: &str,
            cancel: &CancelRequest<'_>,
        ) -> Result<String, String>;
        fn vetted_skills(&self, job: &Value) -> Result<Vec<String>, String> {
            if job_skill_names(job).is_empty() {
                Ok(Vec::new())
            } else {
                Err("Scheduled skills require a configured skill loader".into())
            }
        }
        fn script(
            &self,
            _name: &str,
            _dir: Option<&str>,
            _interpreter: Option<&str>,
        ) -> Result<String, String> {
            Err("Scheduled scripts are not enabled".into())
        }
        fn monitor_url(
            &self,
            _url: &str,
            _limit: usize,
            _redirects: usize,
            _timeout: u64,
        ) -> Result<Vec<u8>, String> {
            Err("URL monitoring requires a safe transport".into())
        }
        fn interrupted(&self, _id: &str) -> bool {
            false
        }
    }

    impl<T> JobSchedule for LocalHost<'_, T> {
        fn parse_schedule(&self, input: &str, job: &Value) -> Result<Value, String> {
            self.store.parse_schedule(input, job)
        }
        fn apply_schedule_update(
            &self,
            job: &mut Value,
            changes: &Value,
            label: &str,
        ) -> Result<(), String> {
            self.store.apply_schedule_update(job, changes, label)
        }
    }

    impl<T> JobStore for LocalHost<'_, T> {
        fn cron_dir(&self) -> &Path {
            self.store.cron_dir()
        }
        fn lock_jobs(&self, fence: Option<&str>) -> Result<Box<dyn DropGuard + '_>, String> {
            self.store.lock_jobs(fence)
        }
        fn load_jobs(&self) -> Result<Vec<Value>, String> {
            self.store.load_jobs()
        }
        fn save_jobs(&self, jobs: &[Value]) -> Result<(), String> {
            self.store.save_jobs(jobs)
        }
        fn create_job(&self, fields: &Value, receipt: &Value) -> Result<Value, String> {
            JobStore::create_job(self.store, fields, receipt)
        }
    }

    fn snapshot(dir: &Path, id: &str) -> io::Result<PathBuf> {
        if matches!(id.trim(), "" | "." | "..") || id.contains(['/', '\\', ':', '\0']) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let out = dir.join("output");
        let folder = out.join(id);
        let path = folder.join(crate::cron::monitor::SNAPSHOT_FILENAME);
        if out.is_symlink() || folder.is_symlink() || path.is_symlink() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(path)
    }

    impl<T: RuntimeBackend> MonitorSource for LocalHost<'_, T> {
        fn run_script(
            &self,
            name: &str,
            dir: Option<&str>,
            interpreter: Option<&str>,
        ) -> Result<String, String> {
            let path = crate::cron::scheduler_script::resolve_script_path(self.home(), name)?;
            crate::cron::lifecycle_guard::check_gateway_lifecycle(None, Some(&path))
                .map_err(|e| e.0)?;
            self.backend.script(
                path.to_str().ok_or("Invalid script path")?,
                dir,
                interpreter,
            )
        }
        fn fetch_safe_url(
            &self,
            url: &str,
            limit: usize,
            redirects: usize,
            timeout: u64,
        ) -> Result<Vec<u8>, String> {
            self.backend.monitor_url(url, limit, redirects, timeout)
        }
        fn last_output(&self, id: &str) -> Option<String> {
            let path = snapshot(self.cron_dir(), id).ok()?;
            if !path.is_file() {
                return None;
            }
            fs::read_to_string(path).ok()
        }
        fn save_full_text(&self, _: &str) -> String {
            "full output retained only in the local monitor snapshot".into()
        }
    }

    impl<T: RuntimeBackend> RunHost for LocalHost<'_, T> {
        fn claim_dispatch(&self, job: &Value) -> Result<bool, String> {
            self.store
                .claim_dispatch(job["id"].as_str().ok_or("missing job id")?)
        }
        fn check_config_and_payload(&self, job: &Value) -> Result<(), String> {
            self.backend.validate(job)
        }
        fn run_prerun_script(&self, job: &Value) -> Result<(bool, String), String> {
            self.run_script(
                job["script"].as_str().ok_or("missing script")?,
                job["workdir"].as_str(),
                job["interpreter"].as_str(),
            )
            .map(|text| (true, text))
        }
        fn publish_monitor(&self, id: &str, output: &str) -> io::Result<()> {
            use std::hash::{BuildHasher, RandomState};
            use std::io::Write;
            let path = snapshot(self.cron_dir(), id)?;
            let mut folder = fs::DirBuilder::new();
            folder.recursive(true);
            let mut options = fs::OpenOptions::new();
            options.create_new(true).write(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
                folder.mode(0o700);
                options.mode(0o600);
            }
            folder.create(path.parent().unwrap())?;
            let tmp = path.with_extension(format!("{:x}.tmp", RandomState::new().hash_one(id)));
            let mut file = options.open(&tmp)?;
            let result = (|| {
                file.write_all(output.as_bytes())?;
                file.sync_all()?;
                drop(file);
                fs::rename(&tmp, &path)
            })();
            if result.is_err() {
                let _ = fs::remove_file(tmp);
            }
            result
        }
        fn execute(
            &self,
            job: &mut Value,
            prepared: &Value,
            extra: Option<&str>,
            cancel: &CancelRequest<'_>,
        ) -> JobResult {
            let result = (|| -> Result<JobResult, String> {
                let id = job["id"].as_str().ok_or("missing job id")?;
                let name = job["name"].as_str().unwrap_or(id);
                let time = utc_iso(now_epoch());
                if truthy(&job["no_agent"]) {
                    self.backend.validate(job)?;
                    let (_, output) = self.run_prerun_script(job)?;
                    let response = if output.trim().is_empty() {
                        SILENT_MARKER.into()
                    } else {
                        output.clone()
                    };
                    return Ok(JobResult {
                        output,
                        final_response: response,
                        error: None,
                    });
                }
                let context = self.cron_dir().join("output");
                if context.is_symlink() {
                    return Err("Invalid output directory".into());
                }
                let notes = Notepad::new(self.home()).render_notepad_section(id);
                let skills = self.backend.vetted_skills(job)?;
                let previous = Ledger::open(self.home())
                    .map(|ledger| {
                        let queue = DeliveryQueue::open(self.home()).ok();
                        previous_output_delivery_note(job, &ledger, queue.as_ref())
                    })
                    .unwrap_or_default();
                let script = &prepared["prerun_script"];
                let Some(prompt) = build_job_prompt(
                    job,
                    PromptInputs {
                        run_time: &time,
                        extra: extra.or_else(|| job["manual_run_prompt"].as_str()),
                        runtime: prepared["monitor_context"].as_str(),
                        script: script[1].as_str().map(|text| (script[0] == true, text)),
                        context_root: Some(&context),
                        context_budget: 100_000,
                        previous_delivery_note: &previous,
                        notepad: &notes,
                        vetted_skills: &skills,
                    },
                )?
                else {
                    return Ok(JobResult::silent());
                };
                if cancel.is_set() {
                    return Err(cancel.reason().into());
                }
                let answer = self.backend.answer(job, &prompt, cancel)?;
                let header = job_doc_header(name, id, &time, "agent");
                let output = format!("{header}\n---\n**Prompt Characters:** {}\n## Prompt\n\n{prompt}\n\n**Response Characters:** {}\n## Response\n\n{answer}\n", prompt.chars().count(), answer.chars().count());
                Ok(JobResult {
                    output,
                    final_response: answer,
                    error: None,
                })
            })();
            result.unwrap_or_else(|e| JobResult::failed(sanitize_persisted_error(&e)))
        }
        fn save_output(&self, id: &str, output: &str) -> Result<(), String> {
            let keep = self.config["cron"]["output_retention"]
                .as_u64()
                .unwrap_or(50);
            self.store
                .save_job_output(id, output, keep as usize)
                .map(|_| ())
                .map_err(|e| e.to_string())
        }
        fn interrupted(&self, id: &str) -> bool {
            self.backend.interrupted(id)
        }
        fn is_silent(&self, response: &str) -> bool {
            response.trim().eq_ignore_ascii_case(SILENT_MARKER)
        }
        fn resolve_incidents(&self, job: &Value) {
            if let (Some(id), Ok(db)) = (job["id"].as_str(), Incidents::open(self.home())) {
                let _ = db.close_incidents_for_recovered_job(id);
            }
        }
        fn failure_incident(
            &self,
            job: &Value,
            error: &str,
            declared: bool,
        ) -> (bool, Option<String>) {
            let Ok(mut db) = Incidents::open(self.home()) else {
                return (false, None);
            };
            let Some(job_id) = job["id"].as_str() else {
                return (false, None);
            };
            let Ok((id, _)) =
                db.upsert_incident(job_id, error, declared.then_some("agent_reported"), None)
            else {
                return (false, None);
            };
            let incident = db.get_incident(&id).ok().flatten().unwrap_or_default();
            let hours = self.config["cron"]["failure_repeat_alert_hours"]
                .as_f64()
                .unwrap_or(6.);
            let suppress = incident["state"] == "closed"
                || (incident["state"] == "alerted"
                    && repeat_alert_withheld(&incident, hours, now_epoch()));
            (suppress, Some(id))
        }
        fn summarize_failure(&self, job: &Value, error: &str) -> String {
            generic_failure_notice(
                job["name"].as_str().unwrap_or("job"),
                job["id"].as_str().unwrap_or_default(),
                &sanitize_persisted_error(error),
            )
        }
    }

    /// A synchronous, explicitly scoped runner. It never opens a network
    /// connection or chooses a fallback provider on its own.
    pub struct LocalRuntime<P> {
        store: CronStore,
        provider: RefCell<P>,
        profile: String,
        config: Value,
        running: RunningJobs,
        health: crate::cron::store_health::StoreHealth,
    }

    impl<P: crate::Provider> RuntimeBackend for LocalRuntime<P> {
        fn validate(&self, job: &Value) -> Result<(), String> {
            if job_route_pinned(job) || truthy(&job["owner_plugin"]) {
                return Err("The local runner cannot substitute a pinned model or plugin".into());
            }
            if delivery_lane_value(job, false) != "local"
                || delivery_lane_value(job, true) != "local"
            {
                return Err("External delivery requires a configured adapter".into());
            }
            if truthy(&job["no_agent"])
                || truthy(&job["script"])
                || job_has_monitor(job)
                || !job_skill_names(job).is_empty()
                || truthy(&job["attach_to_session"])
                || truthy(&job["context_from"])
                || truthy(&job["enabled_toolsets"])
            {
                return Err("This job requires a full scheduler backend".into());
            }
            Ok(())
        }

        fn answer(
            &self,
            _: &Value,
            prompt: &str,
            cancel: &CancelRequest<'_>,
        ) -> Result<String, String> {
            if cancel.is_set() {
                return Err(cancel.reason().into());
            }
            let mut provider = self
                .provider
                .try_borrow_mut()
                .map_err(|_| "Provider is busy")?;
            let message = provider.answer_only(&[json!({"role":"user","content":prompt})])?;
            if cancel.is_set() {
                return Err(cancel.reason().into());
            }
            if message["role"] != "assistant"
                || truthy(&message["tool_calls"])
                || truthy(&message["function_call"])
                || message["finish_reason"] == "interrupted"
            {
                return Err("Expected a complete text-only assistant response".into());
            }
            message["content"]
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| "Missing response text".into())
        }
    }

    impl<P> RunDelivery for LocalRuntime<P> {
        fn profile(&self) -> &str {
            &self.profile
        }
        fn config(&self) -> &Value {
            &self.config
        }
        fn origin_unresolved(&self, _: &Value, _: bool) -> bool {
            true
        }
        fn deliver(&self, job: &mut Value, _: &str, failure: bool) -> Option<String> {
            (delivery_lane_value(job, failure) != "local").then(|| "Local delivery only".into())
        }
    }

    impl<P: crate::Provider> LocalRuntime<P> {
        pub fn new(store: CronStore, profile: &str, config: Value, provider: P) -> Self {
            Self {
                store,
                provider: RefCell::new(provider),
                profile: profile.into(),
                config,
                running: RunningJobs::default(),
                health: Default::default(),
            }
        }

        pub fn store(&self) -> &CronStore {
            &self.store
        }

        /// Run one scan for the supplied IDs only. A provider failure is a
        /// recorded job outcome. The count reports handled runs, not successes.
        pub fn run_due(&self, ids: &[&str]) -> Result<usize, String> {
            use std::hash::{BuildHasher, RandomState};
            if ids.is_empty() || self.config["cron"]["paused"] == true {
                return Ok(0);
            }
            let host = LocalHost {
                store: &self.store,
                config: &self.config,
                backend: self,
            };
            let home = host.home();
            let mut ledger = Ledger::open(home)?;
            let mut queue = DeliveryQueue::open(home)?;
            let mut count = 0;
            let mut seen = HashSet::new();
            for &id in ids {
                if id.is_empty() || !seen.insert(id) {
                    continue;
                }
                let (mut job, execution) = {
                    let _guard = self.store.lock_jobs(Some(id))?;
                    let Some(current) = self.store.get_job(id)? else {
                        continue;
                    };
                    self.validate(&current)?;
                    let events = queue.recover_for_job(Some(id)).map_err(|e| e.to_string())?;
                    for event in &events {
                        host.settle_delivery_event(event)?;
                    }
                    ledger.recover_job(id).map_err(|e| e.to_string())?;
                    if self.running.is_job_running(home, id)
                        || ledger
                            .live_inflight_execution(id)
                            .map_err(|e| e.to_string())?
                            .is_some()
                    {
                        continue;
                    }
                    let mut due = self.store.get_due_jobs_matching(
                        &self.config["cron"],
                        Some(&self.health),
                        |j| j["id"] == id && self.validate(j).is_ok(),
                    )?;
                    if due.len() > 1 {
                        return Err("Duplicate cron job ID".into());
                    }
                    let Some(snapshot) = due.pop() else { continue };
                    let owner = format!(
                        "{}:{:016x}",
                        crate::cron::jobs::machine_id(),
                        RandomState::new().hash_one(id)
                    );
                    let Some(mut claimed) = self.store.claim_job_for_fire(&snapshot, &owner)?
                    else {
                        continue;
                    };
                    for key in ["_scheduled_instant", "_spread_seconds", "last_dispatch"] {
                        if let Some(value) = snapshot.get(key) {
                            claimed[key] = value.clone();
                        }
                    }
                    let record = match ledger.create_execution(
                        id,
                        "scheduler",
                        claimed["_scheduled_instant"].as_str(),
                    ) {
                        Ok(record) => record,
                        Err(error) => {
                            // The outer store lease still excludes edits and other claimants.
                            if !self
                                .store
                                .release_unstarted_claim(&claimed)
                                .map_err(|restore| {
                                    format!("{error}; could not restore dispatch slot: {restore}")
                                })?
                            {
                                return Err(format!(
                                    "{error}; dispatch claim changed, slot not restored"
                                ));
                            }
                            return Err(error.to_string());
                        }
                    };
                    claimed.as_object_mut().unwrap().remove("_unstarted_undo");
                    (claimed, record.id)
                };
                job["execution_id"] = json!(execution);
                let mut runner = JobRunner {
                    home,
                    running: &self.running,
                    ledger: &mut ledger,
                    queue: &mut queue,
                    host: &host,
                    delivery: self,
                    has_adapters: false,
                };
                if runner.run_one_job(job, None, true)? {
                    count += 1;
                } else {
                    ledger
                        .settle_unstarted_execution(&execution, id, "Job already registered")
                        .map_err(|e| e.to_string())?;
                }
            }
            Ok(count)
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::{
            cell::Cell,
            hash::{BuildHasher, RandomState},
            rc::Rc,
        };

        struct Temp(PathBuf);
        impl Temp {
            fn new() -> Self {
                let path = std::env::temp_dir()
                    .join(format!("aa-runtime-{:x}", RandomState::new().hash_one(0)));
                fs::create_dir(&path).unwrap();
                Self(path)
            }
        }
        impl Drop for Temp {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }

        struct Fixture(Rc<Cell<usize>>);
        impl crate::Provider for Fixture {
            fn complete(&mut self, _: &[Value]) -> Result<Value, String> {
                panic!("A scheduled text-only job must use answer_only")
            }
            fn answer_only(&mut self, input: &[Value]) -> Result<Value, String> {
                assert!(input[0]["content"]
                    .as_str()
                    .unwrap()
                    .contains("weekly report"));
                self.0.set(self.0.get() + 1);
                Ok(json!({"role":"assistant","content":"報告済み"}))
            }
        }

        #[test]
        fn due_once_is_archived_and_cannot_replay_after_restart() {
            let dir = Temp::new();
            let db = CronStore::open(&dir.0).unwrap();
            let job = db
                .create_job(&json!({"prompt":"weekly report","schedule":"in 0m","deliver":"local"}))
                .unwrap();
            let id = job["id"].as_str().unwrap();
            let calls = Rc::new(Cell::new(0));
            let runtime = LocalRuntime::new(db, "default", Value::Null, Fixture(calls.clone()));
            assert_eq!(runtime.run_due(&[id, id]).unwrap(), 1);
            drop(runtime);
            let db = CronStore::open(&dir.0).unwrap();
            let stored = db.get_job(id).unwrap().unwrap();
            assert_eq!(stored["state"], "completed");
            assert_eq!(stored["last_status"], "ok");
            assert_eq!(stored["repeat"]["completed"], 1);
            let archived = crate::cron::scheduler_prompt::latest_context(
                &db.cron_dir().join("output"),
                id,
                1000,
            );
            assert_eq!(archived.as_deref(), Some("報告済み"));
            let runtime = LocalRuntime::new(db, "default", Value::Null, Fixture(calls.clone()));
            assert_eq!(runtime.run_due(&[id]).unwrap(), 0);
            assert_eq!(calls.get(), 1);
        }

        #[test]
        fn cancelling_during_provider_call_closes_both_records_without_retry() {
            struct CancelProvider(PathBuf);
            impl crate::Provider for CancelProvider {
                fn complete(&mut self, _: &[Value]) -> Result<Value, String> {
                    panic!("unexpected tool-enabled call")
                }
                fn answer_only(&mut self, _: &[Value]) -> Result<Value, String> {
                    let current =
                        crate::cron::execution_identity::current_cron_execution(&self.0, false)
                            .expect("active cron context");
                    crate::cron::cancellation::request_cancel(
                        &self.0,
                        &current.execution_id,
                        Some("operator stop"),
                    )
                    .map_err(|e| e.to_string())?;
                    Ok(json!({"role":"assistant","content":"discard this result"}))
                }
            }
            let dir = Temp::new();
            let db = CronStore::open(&dir.0).unwrap();
            let job = db
                .create_job(&json!({"prompt":"report","schedule":"in 0m","deliver":"local"}))
                .unwrap();
            let id = job["id"].as_str().unwrap();
            let runtime =
                LocalRuntime::new(db, "default", Value::Null, CancelProvider(dir.0.clone()));
            assert_eq!(runtime.run_due(&[id]).unwrap(), 1);
            let saved = runtime.store().get_job(id).unwrap().unwrap();
            assert_eq!(saved["last_status"], "cancelled");
            assert_eq!(saved["repeat"]["completed"], 1);
            assert!(saved["last_error"].is_null());
            assert!(saved["fire_claim"].is_null() && saved["run_claim"].is_null());
            let row = Ledger::open(&dir.0)
                .unwrap()
                .latest_execution(id)
                .unwrap()
                .unwrap();
            assert_eq!(row.status, "cancelled");
            assert!(!crate::cron::cancellation::cancel_requested(
                &dir.0, &row.id
            ));
            assert_eq!(runtime.run_due(&[id]).unwrap(), 0);
        }

        #[test]
        fn no_implicit_model_fallback_or_delivery() {
            let dir = Temp::new();
            let db = CronStore::open(&dir.0).unwrap();
            let calls = Rc::new(Cell::new(0));
            let runtime = LocalRuntime::new(db, "default", Value::Null, Fixture(calls.clone()));
            for change in [
                json!({"model":"explicit"}),
                json!({"deliver":"slack:channel"}),
            ] {
                let mut fields = json!({"prompt":"weekly report","schedule":"in 0m"});
                fields
                    .as_object_mut()
                    .unwrap()
                    .extend(change.as_object().unwrap().clone());
                let job = runtime.store().create_job(&fields).unwrap();
                let id = job["id"].as_str().unwrap();
                assert!(runtime.run_due(&[id]).is_err());
                assert!(runtime.store().get_job(id).unwrap().unwrap()["run_claim"].is_null());
            }
            assert_eq!(calls.get(), 0);
        }
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new(
        "_AMATERAS_CRON_EXTERNAL_WORKER",
        InputType::Text,
        None,
    )]
};

crate::hermes_cli::config::readers! {
    CronCfg {
        allow_agent_scheduling,
        cleanup_timeout_seconds,
    }
    AgentCfg {
        disabled_toolsets,
        prefill_messages_file => "",
    }
    Cfg {
        mcp_servers,
        agent => {},
        prefill_messages_file => "",
    }
    Ucfg {
        cron => {},
    }
    LocalCfg {
        model,
        cron,
        network => {},
        agent_max_turns ["agent", "max_turns"],
        max_turns,
        provider_routing,
        openrouter_min_coding_score ["openrouter", "min_coding_score"],
    }
    ModelCfg {
        default,
        model,
        name,
    }
    NetCfg {
        force_ipv4,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct CronJobConfig {
        cfg: serde_json::Map<String, serde_json::Value>,
        model: String,
        model_cfg: serde_json::Value,
        cron_default_provider: String,
    }
}

crate::native::failure::named! {
    CronPromptInjectionBlocked: ["Exception"],
}

crate::native::patterns::compiled!(
    STALE_YIELD_PATTERN,
    r#"stale code: booted on (\S+), disk is at (\S+)\)"#
);

crate::native::inputs::fields! {
    Payload {
        multiplex_active => false,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        model || "",
        provider || "",
    }
    Job {
        base_url,
        deliver,
        enabled => true,
        enabled_toolsets,
        failure_streak || 0,
        fire_claim,
        last_delivery_queued,
        manual_run_at,
        manual_run_prompt,
        model,
        model_unreachable ["_model_unreachable"],
        name,
        no_agent,
        notification_all_targets_suppressed ["_notification_all_targets_suppressed"],
        preflight_alerted,
        prompt,
        provider,
        quota_hold_seconds ["_quota_hold_seconds"],
        reasoning_effort,
        repeat || {},
        run_claim,
        schedule_display => "N/A",
        scheduled_instant ["_scheduled_instant"],
        script,
        session_storage_busy ["_session_storage_busy"],
        workdir || "",
    }
    Result {
        completed,
        failed,
        messages => [],
        model || "",
        response_silent,
        turn_exit_reason || "",
    }
    Row {
        claimed_at,
    }
}

pub const DEFAULT_FAILURE_REPEAT_ALERT_HOURS: f64 = 6.0;
pub const INFLIGHT_MIN_ALLOWANCE_MINUTES: f64 = 30.0;
pub const DEFAULT_SCRIPT_TIMEOUT: usize = 3600;
pub const RUN_CLAIM_HEARTBEAT_SECONDS: f64 = 60.0;
pub const FIRE_CLAIM_MISS_CONFIRM_SECONDS: f64 = 1.0;
pub const DEAD_OWNER_REAP_INTERVAL_SECONDS: f64 = 300.0;
pub const WORKTREE_MAINTENANCE_INTERVAL_SECONDS: f64 = 6.0 * 3600.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Cfg {
        model || {},
        openrouter || {},
        provider_routing || {},
    }
    CronCfgForModel {
        model || "",
        model_provider || "",
    }
    Current {
        status,
    }
    HolderStatus {
        code_sha,
    }
    QueuedJob {
        failure_incident_id ["_failure_incident_id"],
        notification_all_targets_suppressed ["_notification_all_targets_suppressed"],
    }
    Runtime {
        api_mode,
        args,
        base_url,
        command,
        request_overrides,
        requested_provider,
    }
    Ucfg {
        cron => {},
    }
    WorkerState {
        future,
    }
}

crate::native::inputs::required! {
    DeliveryTarget {
        chat_id,
        platform,
    }
    Execution {
        id,
    }
    Job {
        base_url,
        execution_id,
        id,
        origin,
    }
    Payload {
        job,
        profile_home,
    }
    Queued {
        status,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Lowered {
        emfile ["emfile"],
    }
    PerJob {
        no_mcp ["no_mcp"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Job {
        name_or_id ["name", "id"],
        name_or_prompt ["name", "prompt"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Acknowledgement {
        execution_id,
        pid,
    }
    AgentCfg {
        disabled_toolsets,
        prefill_messages_file => "",
    }
    Cfg {
        agent => {},
        mcp_servers,
        prefill_messages_file => "",
    }
    Claim {
        by || "",
    }
    CronCfg {
        allow_agent_scheduling,
        cleanup_timeout_seconds,
    }
    Incident {
        alerted_at,
        state,
    }
    Latest {
        status,
    }
    Pr {
        ignore,
        only,
        order,
        sort,
    }
    Repeat {
        times,
    }
    Schedule {
        expr || "",
        kind,
        minutes,
    }
}

crate::native::inputs::assign! {
    ClaimedJob {
        set_execution_id ["execution_id"],
        set_scheduled_instant ["_scheduled_instant"],
    }
    Job {
        set_execution_id ["execution_id"],
        set_last_delivery_queued ["last_delivery_queued"],
        set_quota_hold_seconds ["_quota_hold_seconds"],
    }
    MarkKwargs {
        set_delivery_error ["delivery_error"],
        set_expected_fire_owner ["expected_fire_owner"],
        set_ladder_rung ["ladder_rung"] => true,
    }
    QueuedJob {
        set_failure_incident_id ["_failure_incident_id"],
    }
    Runtime {
        set_fallback_notice ["_fallback_notice"],
        set_provider ["provider"],
    }
    RuntimeKwargs {
        set_explicit_base_url ["explicit_base_url"],
    }
    WorkerState {
        set_future ["future"],
    }
}

crate::native::inputs::checks! {
    CronCfg {
        has_allow_agent_scheduling ["allow_agent_scheduling"] truthy,
    }
    Job {
        has_base_url ["base_url"] truthy,
        has_execution_id ["execution_id"] truthy,
        has_model ["model"] truthy,
        has_no_agent ["no_agent"] truthy,
        has_notification_all_targets_suppressed ["_notification_all_targets_suppressed"] truthy,
    }
    QueuedJob {
        has_notification_all_targets_suppressed ["_notification_all_targets_suppressed"] truthy,
    }
    Repeat {
        times_is_not_null ["times"] ne => null,
    }
    Result {
        completed_is_false ["completed"] eq => false,
        failed_is_true ["failed"] eq => true,
    }
}

crate::native::inputs::normalized! {
    Entry {
        model_strip ["model"] trim true true => "",
        provider_strip ["provider"] trim true true => "",
    }
    Result {
        final_response_strip ["final_response"] trim false true => "",
    }
    Runtime {
        provider_strip_lower ["provider"] trim_lower true true => "",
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
        assert!(start_owned_run(&mut db, &json!({"id":"other"}), &row.id)
            .unwrap()
            .is_none());
        let job = json!({"id":"one"});
        let record = start_owned_run(&mut db, &job, &row.id).unwrap().unwrap();
        assert_eq!(record.status, "running");
        assert!(start_owned_run(&mut db, &job, &row.id).unwrap().is_none());
        let home = Path::new(".");
        with_cron_execution(home, "default", &job, &record, || {
            assert_eq!(
                crate::cron::execution_identity::current_cron_execution(home, false)
                    .unwrap()
                    .execution_id,
                row.id
            );
        });
        assert!(crate::cron::execution_identity::current_cron_execution(home, false).is_none());
    }

    #[test]
    fn canonical_delivery_is_durable_and_idempotent() {
        let mut queue =
            DeliveryQueue::from_connection(Connection::open_in_memory().unwrap()).unwrap();
        let mut run = RunOutcome {
            job: json!({"id":"job","execution_id":"one","deliver":"origin"}),
            failure_incident_id: Some("incident".into()),
            should_deliver: true,
            ..RunOutcome::default()
        };
        enqueue_delivery(&mut queue, &mut run, "one", "message").unwrap();
        enqueue_delivery(&mut queue, &mut run, "one", "duplicate").unwrap();
        assert_eq!(
            run.job["last_delivery_queued"]["canonical"]["status"],
            "pending"
        );
        assert_eq!(
            super::super::scheduler_bookkeeping::classify_delivery_outcome(&run, "origin"),
            "queued"
        );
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
        assert_eq!(
            registry.get_restart_wait_cron_counts(),
            json!({"awaitable":0,"restart_safe":0,"wedged":1})
        );
        drop(second);
        assert!(!registry.is_job_running(root, "x"));
    }
}
