//! Complete one scheduler execution. Keep the receipt journal until durable
//! bookkeeping succeeds and fence updates against a replaced fire owner.
use super::{
    jobs_error_text::sanitize_persisted_error, jobs_normalize::truthy,
    unreachable_retry::is_retry_run,
};
use serde_json::{json, Value};
use std::{
    sync::{mpsc, Arc, Mutex},
    thread,
    time::Duration,
};

pub const EMPTY_RESPONSE_ERROR: &str =
    "Agent completed but produced empty response (model error, timeout, or misconfiguration)";
#[derive(Debug, Default, Clone)]
pub struct RunOutcome {
    pub job: Value,
    pub success: bool,
    pub error: Option<String>,
    pub delivery_error: Option<String>,
    pub should_deliver: bool,
    pub unresolved_origin: bool,
    pub incident_acked: bool,
    pub blocked_config: bool,
    pub failure_incident_id: Option<String>,
}
pub fn fail_empty_response(outcome: &mut RunOutcome, final_response: &str) {
    if outcome.success && final_response.trim().is_empty() {
        outcome.success = false;
        outcome.error = Some(EMPTY_RESPONSE_ERROR.into())
    }
}

pub fn classify_delivery_outcome(outcome: &RunOutcome, normalized_deliver: &str) -> &'static str {
    if outcome
        .delivery_error
        .as_deref()
        .is_some_and(|s| !s.is_empty())
    {
        "failed"
    } else if outcome.should_deliver && truthy(&outcome.job["last_delivery_queued"]) {
        "queued"
    } else if truthy(&outcome.job["_notification_all_targets_suppressed"]) {
        "suppressed"
    } else if outcome.should_deliver && outcome.unresolved_origin {
        "not_configured"
    } else if outcome.should_deliver && normalized_deliver != "local" {
        "delivered"
    } else if outcome.incident_acked && !outcome.success {
        "suppressed_acked"
    } else {
        "suppressed"
    }
}

pub trait Bookkeeping {
    fn update_job(&self, id: &str, fields: &Value) -> Result<(), String>;
    fn self_removal_delivery_allowed(&self, id: &str) -> bool;
    fn mark_job_run(&self, outcome: &RunOutcome, fields: &Value) -> Result<bool, String>;
    fn normalized_delivery_lane(&self, job: &Value, for_failure: bool) -> String;
    fn record_delivery_result(
        &self,
        outcome: &RunOutcome,
        execution_id: &str,
        direct: bool,
    ) -> Result<(), String>;
    fn settled_outcome(&self, execution_id: &str) -> Option<String>;
    fn mark_incident_alerted(&self, id: Option<&str>);
    /// False on recovery means the current execution still exists in a nonterminal state.
    fn finish_execution(
        &self,
        id: &str,
        success: bool,
        error: Option<&str>,
        delivery: Option<&str>,
        recover_job: Option<&str>,
    ) -> Result<bool, String>;
    fn settle_quietly(&self, job_id: &str, execution_id: &str);
    fn remove_journal(&self, job_id: &str, execution_id: &str) -> Result<(), String>;
}

pub fn finish_interrupted_run(
    store: &impl Bookkeeping,
    job_id: &str,
    execution_id: &str,
    delivery_error: Option<&str>,
) -> Result<(), String> {
    if let Some(error) = delivery_error.filter(|s| !s.is_empty()) {
        let _ = store.update_job(
            job_id,
            &json!({"last_delivery_error":sanitize_persisted_error(error)}),
        );
    }
    store
        .finish_execution(
            execution_id,
            false,
            Some("Interrupted by gateway shutdown before terminal completion."),
            None,
            None,
        )
        .map(|_| ())
}

fn mark_fields(run: &mut RunOutcome, execution: &str, owner: Option<&str>) -> Value {
    let mut fields =
        json!({"delivery_error":run.delivery_error,"silent":run.success&&!run.should_deliver});
    let job = &mut run.job;
    if !truthy(&job["no_agent"]) {
        fields["execution_id"] = execution.into()
    }
    if is_retry_run(job) {
        fields["ladder_rung"] = true.into()
    }
    if let Some(obj) = job.as_object_mut() {
        if !run.success {
            for (key, dest) in [
                ("_model_unreachable", "model_unreachable"),
                ("_session_storage_busy", "storage_busy"),
            ] {
                if obj.remove(key).as_ref().is_some_and(truthy) {
                    fields[dest] = true.into()
                }
            }
        }
        if let Some(hold) = obj
            .remove("_quota_hold_seconds")
            .filter(|h| !run.success && truthy(h))
        {
            fields["quota_hold_seconds"] = hold;
            fields["recover_consumed_fire"] =
                obj.get("_scheduled_instant").is_some_and(truthy).into();
        }
    }
    if run.success
        && run.delivery_error.as_deref().unwrap_or("").is_empty()
        && run.should_deliver
        && truthy(&job["last_delivery_queued"])
    {
        fields["status"] = "delivery_queued".into()
    }
    if run.blocked_config {
        fields["status"] = "blocked_config".into()
    }
    if let Some(owner) = owner {
        fields["expected_fire_owner"] = owner.into()
    }
    fields
}

pub fn finish_completed_run(
    store: &impl Bookkeeping,
    run: &mut RunOutcome,
    fire_owner: Option<&str>,
    execution_id: &str,
    recovered: bool,
    has_adapters: bool,
) -> Result<bool, String> {
    let id = run.job["id"].as_str().ok_or("missing job id")?.to_owned();
    if !run.should_deliver && truthy(&run.job["last_delivery_queued"]) {
        run.job["last_delivery_queued"] = Value::Null;
    }
    let mut fields = mark_fields(run, execution_id, fire_owner);
    if !run.should_deliver {
        fields["clear_delivery_queue"] = true.into();
    }
    let marked = store.self_removal_delivery_allowed(&id) || store.mark_job_run(run, &fields)?;
    if fire_owner.is_some() && !marked {
        store.finish_execution(
            execution_id,
            false,
            Some("Fire claim ownership lost before terminal completion."),
            None,
            None,
        )?;
        return Ok(true);
    }
    let mut delivery =
        classify_delivery_outcome(run, &store.normalized_delivery_lane(&run.job, !run.success))
            .to_owned();
    if matches!(delivery.as_str(), "failed" | "delivered") {
        let external =
            std::env::var_os("_AMATERAS_CRON_EXTERNAL_WORKER").is_some_and(|s| !s.is_empty());
        store.record_delivery_result(run, execution_id, !has_adapters && !external)?;
    }
    if delivery == "queued" {
        if let Some(settled) = store
            .settled_outcome(execution_id)
            .filter(|s| !s.is_empty())
        {
            delivery = settled
        }
    }
    if !run.success && matches!(delivery.as_str(), "delivered" | "not_configured") {
        store.mark_incident_alerted(run.failure_incident_id.as_deref())
    }
    let finished = store.finish_execution(
        execution_id,
        run.success,
        run.error.as_deref(),
        Some(&delivery),
        recovered.then_some(id.as_str()),
    )?;
    if recovered && !finished {
        return Ok(false);
    }
    if truthy(&run.job["last_delivery_queued"]) {
        store.settle_quietly(&id, execution_id)
    }
    store.remove_journal(&id, execution_id)?;
    Ok(true)
}

type Cleanup = Box<dyn FnOnce() + Send>;
#[derive(Default)]
struct FinalizationLatch {
    disabled: bool,
    in_flight: usize,
    pending: Vec<Cleanup>,
}
struct Flight(Arc<Mutex<FinalizationLatch>>);
impl Drop for Flight {
    fn drop(&mut self) {
        let pending = {
            let mut state = self.0.lock().unwrap();
            state.in_flight -= 1;
            if !state.disabled || state.in_flight > 0 {
                return;
            }
            std::mem::take(&mut state.pending)
        };
        for task in pending {
            task()
        }
    }
}
/// All handles created by beside share timeout state. Already running database
/// calls may complete after timeout, so defer teardown until the last one exits.
pub struct BoundedCronSessionDb<T> {
    target: Arc<T>,
    latch: Arc<Mutex<FinalizationLatch>>,
    timeout: Duration,
}
impl<T: Send + Sync + 'static> BoundedCronSessionDb<T> {
    pub fn new(target: Arc<T>, timeout: Duration) -> Self {
        Self {
            target,
            latch: Default::default(),
            timeout,
        }
    }
    pub fn beside<U>(&self, target: Arc<U>) -> BoundedCronSessionDb<U> {
        BoundedCronSessionDb {
            target,
            latch: self.latch.clone(),
            timeout: self.timeout,
        }
    }
    pub fn defer_until_settled(&self, finish: Cleanup) -> Result<(), Cleanup> {
        let mut state = self.latch.lock().unwrap();
        if !state.disabled {
            return Err(finish);
        }
        if state.in_flight > 0 {
            state.pending.push(finish)
        } else {
            drop(state);
            thread::spawn(finish);
        }
        Ok(())
    }
    pub fn call<R: Send + 'static>(
        &self,
        name: &str,
        op: impl FnOnce(&T) -> Result<R, String> + Send + 'static,
    ) -> Result<R, String> {
        {
            let mut state = self.latch.lock().unwrap();
            if state.disabled {
                return Err("session finalization disabled after prior cleanup failure".into());
            }
            state.in_flight += 1;
        }
        let guard = Flight(self.latch.clone());
        let target = self.target.clone();
        let (send, recv) = mpsc::channel();
        thread::Builder::new()
            .spawn(move || {
                let result = op(&target);
                drop(guard);
                let _ = send.send(result);
            })
            .map_err(|e| e.to_string())?;
        match recv.recv_timeout(self.timeout) {
            Ok(v) => v,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                Err(format!("session finalization method {name} failed"))
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                self.latch.lock().unwrap().disabled = true;
                Err(format!("session finalization method {name} timed out"))
            }
        }
    }
}

pub trait CronSessions: Send + Sync + 'static {
    fn lifecycle(&self, id: &str) -> Result<Option<String>, String>;
    fn update_cwd(&self, id: &str, workdir: &str) -> Result<(), String>;
    fn end(&self, id: &str, reason: &str) -> Result<(), String>;
    fn set_title(&self, id: &str, title: &str) -> Result<(), String>;
}

impl<T: CronSessions> CronSessions for BoundedCronSessionDb<T> {
    fn lifecycle(&self, id: &str) -> Result<Option<String>, String> {
        let id = id.to_owned();
        self.call("lifecycle", move |db| db.lifecycle(&id))
    }
    fn update_cwd(&self, id: &str, workdir: &str) -> Result<(), String> {
        let (id, dir) = (id.to_owned(), workdir.to_owned());
        self.call("update_cwd", move |db| db.update_cwd(&id, &dir))
    }
    fn end(&self, id: &str, reason: &str) -> Result<(), String> {
        let (id, reason) = (id.to_owned(), reason.to_owned());
        self.call("end", move |db| db.end(&id, &reason))
    }
    fn set_title(&self, id: &str, title: &str) -> Result<(), String> {
        let (id, title) = (id.to_owned(), title.to_owned());
        self.call("set_title", move |db| db.set_title(&id, &title))
    }
}

pub fn end_and_release_cron_session(
    sessions: &impl CronSessions,
    session_id: &str,
    workdir: Option<&str>,
    agent_end_on_close: Option<&mut bool>,
    close: impl FnOnce() -> Result<(), String>,
) {
    let reason = match sessions.lifecycle(session_id).ok().flatten().as_deref() {
        Some("interrupted" | "error" | "empty") => "cron_incomplete_no_output",
        _ => "cron_complete",
    };
    if let Some(dir) = workdir.filter(|s| !s.is_empty()) {
        let _ = sessions.update_cwd(session_id, dir);
    }
    if sessions.end(session_id, reason).is_ok() {
        if let Some(flag) = agent_end_on_close {
            *flag = false
        }
    }
    let _ = close();
}

/// Profile-local scheduler storage. The runtime backend does not control which
/// profile receives a receipt or which execution is allowed to settle it.
pub struct LocalHost<'a, T> {
    pub store: &'a crate::cron::jobs::CronStore,
    pub config: &'a serde_json::Value,
    pub backend: &'a T,
}

impl<T> LocalHost<'_, T> {
    pub fn home(&self) -> &std::path::Path {
        use super::job_definition::JobStore;
        self.store
            .cron_dir()
            .parent()
            .expect("CronStore always opens <home>/cron")
    }

    /// Only change the current job under its write lock, never publish the
    /// potentially stale snapshot captured at the start of the run.
    fn edit_current_job(
        &self,
        id: &str,
        edit: impl FnOnce(&mut Value) -> Result<(), String>,
    ) -> Result<(), String> {
        use super::job_definition::JobStore;
        let _guard = self.store.lock_jobs(Some(id))?;
        let mut jobs = self.store.load_jobs()?;
        let Some(job) = jobs.iter_mut().find(|job| job["id"] == id) else {
            return Ok(());
        };
        let before = job.clone();
        edit(job)?;
        if *job != before {
            self.store.save_jobs(&jobs)?;
        }
        Ok(())
    }

    /// The gateway can retry settlement after the queue drain. A response from
    /// a previous execution must never replace the most recent job status.
    pub fn settle_delivery(&self, job_id: &str, execution_id: &str) -> Result<(), String> {
        let queue = super::delivery_queue::DeliveryQueue::open(self.home())?;
        let ledger = super::executions::Ledger::open(self.home())?;
        self.edit_current_job(job_id, |job| {
            super::delivery_outcome::settle_queued_delivery(
                &queue,
                &ledger,
                job,
                execution_id,
                None,
            )
            .map_err(|e| e.to_string())?;
            Ok(())
        })
    }

    /// Local incident storage has no authority to select an alternate route
    /// or send messages. The gateway handles notification routing.
    fn record_output_delivery(&self, job: &Value, status: &str) -> Result<(), String> {
        use super::incidents::{Incidents, DELIVERY_FAILURE_TYPE};
        let id = job["id"].as_str().ok_or("missing job id")?;
        let mut db = Incidents::open(self.home())?;
        match status {
            "delivered" if !truthy(&job["_bot_chat_delivery_receipts"]) => {
                db.resolve_delivery_incidents(id)
                    .map_err(|e| e.to_string())?;
            }
            "failed" | "unknown" => {
                let target = super::scheduler_delivery::delivery_lane_value(job, false);
                let detail = format!("output delivery to {target} failed");
                db.upsert_incident(id, &detail, Some(DELIVERY_FAILURE_TYPE), None)
                    .map_err(|e| e.to_string())?;
            }
            _ => {}
        }
        Ok(())
    }

    pub fn settle_delivery_event(
        &self,
        event: &super::delivery_queue::DeliveryEvent,
    ) -> Result<(), String> {
        let job_id = event.job["id"].as_str().ok_or("missing job id")?;
        let id = &event.status.execution_id;
        if !event.status.terminal() {
            return Ok(());
        }
        use super::job_definition::JobStore;
        let _guard = self.store.lock_jobs(Some(job_id))?;
        let ledger = super::executions::Ledger::open(self.home())?;
        let Some(row) = ledger.get_execution(id).map_err(|e| e.to_string())? else {
            return Ok(());
        };
        if row.job_id != job_id {
            return Ok(());
        }
        self.settle_delivery(job_id, id)?;
        let latest = ledger
            .latest_executions(&[job_id])
            .map_err(|e| e.to_string())?;
        if latest.get(job_id).is_none_or(|row| row.id != *id) {
            return Ok(());
        }
        if !event.for_failure {
            self.record_output_delivery(&event.job, &event.status.status)?;
        } else if event.status.status == "delivered" {
            self.mark_incident_alerted(event.job["_failure_incident_id"].as_str());
        }
        Ok(())
    }
}

impl<T> Bookkeeping for LocalHost<'_, T> {
    fn update_job(&self, id: &str, fields: &Value) -> Result<(), String> {
        let updates = fields
            .as_object()
            .ok_or("expected delivery bookkeeping fields")?;
        if !updates
            .keys()
            .all(|key| matches!(key.as_str(), "last_delivery_error" | "last_delivery_queued"))
        {
            return Err("invalid delivery bookkeeping field".into());
        }
        self.edit_current_job(id, |job| {
            for (key, value) in updates {
                job[key.as_str()] = value.clone();
            }
            Ok(())
        })
    }

    fn self_removal_delivery_allowed(&self, _id: &str) -> bool {
        // An absent job is not proof that this execution removed itself.
        false
    }

    fn mark_job_run(&self, outcome: &RunOutcome, fields: &Value) -> Result<bool, String> {
        self.store.mark_job_run(
            outcome.job["id"].as_str().ok_or("missing job id")?,
            outcome.success,
            outcome.error.as_deref(),
            fields,
            self.config,
        )
    }

    fn normalized_delivery_lane(&self, job: &Value, for_failure: bool) -> String {
        super::scheduler_delivery::delivery_lane_value(job, for_failure)
    }

    fn record_delivery_result(
        &self,
        outcome: &RunOutcome,
        _execution_id: &str,
        _direct: bool,
    ) -> Result<(), String> {
        if outcome.success {
            let lane = self.normalized_delivery_lane(&outcome.job, false);
            self.record_output_delivery(&outcome.job, classify_delivery_outcome(outcome, &lane))?;
        }
        Ok(())
    }

    fn settled_outcome(&self, execution_id: &str) -> Option<String> {
        let queue = super::delivery_queue::DeliveryQueue::open(self.home()).ok()?;
        super::delivery_outcome::settled_outcome(&queue, execution_id, None)
            .ok()?
            .map(|row| row.status)
    }

    fn mark_incident_alerted(&self, id: Option<&str>) {
        if let Some(id) = id.filter(|s| !s.is_empty()) {
            if let Ok(db) = super::incidents::Incidents::open(self.home()) {
                let _ = db.set_incident_state(id, "alerted");
            }
        }
    }

    fn finish_execution(
        &self,
        id: &str,
        success: bool,
        error: Option<&str>,
        delivery: Option<&str>,
        recover_job: Option<&str>,
    ) -> Result<bool, String> {
        use super::executions::{Ledger, FIRER_FINISHED_STATES};
        let mut ledger = Ledger::open(self.home())?;
        let Some(job_id) = recover_job else {
            let row = ledger
                .finish_execution(id, success, error, delivery, false)
                .map_err(|e| e.to_string())?;
            return Ok(row.is_some());
        };
        if ledger
            .recover_receipted_execution(id, job_id, success, error, delivery)
            .map_err(|e| e.to_string())?
            .is_some()
        {
            return Ok(true);
        }
        // A live firer retains its journal. Legacy calls may have no ledger row.
        let row = ledger.get_execution(id).map_err(|e| e.to_string())?;
        Ok(row.is_none_or(|r| {
            r.job_id == job_id && FIRER_FINISHED_STATES.contains(&r.status.as_str())
        }))
    }

    fn settle_quietly(&self, job_id: &str, execution_id: &str) {
        let _ = self.settle_delivery(job_id, execution_id);
    }

    fn remove_journal(&self, job_id: &str, execution_id: &str) -> Result<(), String> {
        let path = super::scheduler_authority::journal_path(self.home(), job_id, execution_id);
        match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.to_string()),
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

crate::native::inputs::fields! {
    @module result_inputs;
    Job {
        last_delivery_queued,
        no_agent,
        notification_all_targets_suppressed ["_notification_all_targets_suppressed"],
        scheduled_instant ["_scheduled_instant"],
    }
    Result {
        error,
        value,
    }
}

crate::native::inputs::required! {
    Current {
        status,
    }
    Job {
        id,
    }
}

crate::native::inputs::edits! {
    Job {
        pop_model_unreachable remove ["_model_unreachable"] => false,
        pop_quota_hold_seconds remove ["_quota_hold_seconds"] => null,
        pop_session_storage_busy remove ["_session_storage_busy"] => false,
    }
}

crate::native::inputs::assign! {
    Job {
        set_last_delivery_queued ["last_delivery_queued"] => null,
    }
    MarkKwargs {
        set_execution_id ["execution_id"],
        set_expected_fire_owner ["expected_fire_owner"],
        set_ladder_rung ["ladder_rung"] => true,
        set_model_unreachable ["model_unreachable"] => true,
        set_quota_hold_seconds ["quota_hold_seconds"],
        set_recover_consumed_fire ["recover_consumed_fire"],
        set_silent ["silent"],
        set_status ["status"],
        set_storage_busy ["storage_busy"] => true,
    }
    Result {
        set_error ["error"],
        set_value ["value"],
    }
}

crate::native::inputs::checks! {
    Job {
        has_last_delivery_queued ["last_delivery_queued"] truthy,
        has_no_agent ["no_agent"] truthy,
        has_notification_all_targets_suppressed ["_notification_all_targets_suppressed"] truthy,
        has_scheduled_instant ["_scheduled_instant"] truthy,
    }
}

#[cfg(test)]
mod local_host_tests {
    use super::*;
    use crate::cron::{
        delivery_queue::{DeliveryEvent, DeliveryQueue},
        executions::Ledger,
        incidents::Incidents,
        jobs::CronStore,
        scheduler_authority::journal_path,
    };
    use std::{
        fs,
        hash::{BuildHasher, RandomState},
        path::PathBuf,
    };

    struct Profile(PathBuf);
    impl Profile {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "amateras-bookkeeping-{:x}",
                RandomState::new().hash_one(1)
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Profile {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn delivery_queue_settles_job_and_ledger_after_completion() {
        let profile = Profile::new();
        let store = CronStore::open(&profile.0).unwrap();
        let host = LocalHost {
            store: &store,
            config: &Value::Null,
            backend: &(),
        };
        let mut job = store
            .create_job(&json!({"prompt":"test", "schedule":"in 1h"}))
            .unwrap();
        let id = job["id"].as_str().unwrap().to_owned();
        assert!(store.claim_dispatch(&id).unwrap());
        let mut ledger = Ledger::open(host.home()).unwrap();
        let key = ledger.create_execution(&id, "direct", None).unwrap().id;
        ledger.mark_execution_running(&key).unwrap().unwrap();
        let mut queue = DeliveryQueue::open(host.home()).unwrap();
        queue.enqueue(&key, &job, "sample", false).unwrap();
        job["last_delivery_queued"] = json!({"canonical":{"execution_id":key,"status":"pending"}});
        let mut run = RunOutcome {
            job,
            success: true,
            should_deliver: true,
            ..RunOutcome::default()
        };
        let path = journal_path(host.home(), &id, &key);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "{}").unwrap();
        assert!(finish_completed_run(&host, &mut run, None, &key, false, false).unwrap());
        assert!(!path.exists());
        assert_eq!(
            store.get_job(&id).unwrap().unwrap()["last_status"],
            "delivery_queued"
        );
        let claim = queue.claim_next(Some(&key)).unwrap().unwrap();
        assert!(queue.finish(&claim, None, false).unwrap());
        let event = DeliveryEvent {
            job: claim.job.clone(),
            status: queue.get_status(&key).unwrap().unwrap(),
            for_failure: false,
        };
        host.settle_delivery_event(&event).unwrap();
        assert_eq!(host.settled_outcome(&key).as_deref(), Some("delivered"));
        assert_eq!(
            ledger
                .get_execution(&key)
                .unwrap()
                .unwrap()
                .delivery_outcome
                .as_deref(),
            Some("delivered")
        );
        assert_eq!(store.get_job(&id).unwrap().unwrap()["last_status"], "ok");

        // Late duplicate success must not close a newer delivery incident.
        let newer = ledger.create_execution(&id, "direct", None).unwrap().id;
        ledger.mark_execution_running(&newer).unwrap().unwrap();
        host.record_output_delivery(&event.job, "failed").unwrap();
        host.settle_delivery_event(&event).unwrap();
        let db = Incidents::open(host.home()).unwrap();
        assert_eq!(db.list_incidents(Some("detected")).unwrap().len(), 1);
    }

    #[test]
    fn recovery_keeps_a_live_owners_journal() {
        let profile = Profile::new();
        let store = CronStore::open(&profile.0).unwrap();
        let host = LocalHost {
            store: &store,
            config: &Value::Null,
            backend: &(),
        };
        let job = store
            .create_job(&json!({"prompt":"run", "schedule":"in 1h"}))
            .unwrap();
        let id = job["id"].as_str().unwrap().to_owned();
        let mut ledger = Ledger::open(host.home()).unwrap();
        let key = ledger.create_execution(&id, "direct", None).unwrap().id;
        ledger.mark_execution_running(&key).unwrap().unwrap();
        let path = journal_path(host.home(), &id, &key);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "{}").unwrap();
        let mut run = RunOutcome {
            job,
            success: true,
            ..RunOutcome::default()
        };
        assert!(!finish_completed_run(&host, &mut run, None, &key, true, false).unwrap());
        assert!(path.exists());
        assert!(host
            .finish_execution(&key, true, None, Some("suppressed"), None)
            .unwrap());
        assert!(finish_completed_run(&host, &mut run, None, &key, true, false).unwrap());
        assert!(!path.exists());
        assert_eq!(
            store.get_job(&id).unwrap().unwrap()["repeat"]["completed"],
            1
        );
    }

    #[test]
    fn output_delivery_incidents_do_not_overwrite_job_settings() {
        let profile = Profile::new();
        let store = CronStore::open(&profile.0).unwrap();
        let host = LocalHost {
            store: &store,
            config: &Value::Null,
            backend: &(),
        };
        let mut run = RunOutcome {
            job: json!({"id":"job","deliver":"origin"}),
            success: true,
            should_deliver: true,
            delivery_error: Some("delivery failed".into()),
            ..RunOutcome::default()
        };
        assert!(host
            .update_job("job", &json!({"prompt":"replace"}))
            .is_err());
        host.record_delivery_result(&run, "exec", false).unwrap();
        let db = Incidents::open(host.home()).unwrap();
        let rows = db.list_incidents(Some("detected")).unwrap();
        assert_eq!(rows.len(), 1);
        let key = rows[0]["id"].as_str().unwrap();
        host.mark_incident_alerted(Some(key));
        assert_eq!(db.get_incident(key).unwrap().unwrap()["state"], "alerted");
        run.delivery_error = None;
        host.record_delivery_result(&run, "next", false).unwrap();
        assert_eq!(db.get_incident(key).unwrap().unwrap()["state"], "resolved");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failed_delivery_takes_precedence_over_queued_and_suppressed() {
        let mut outcome = RunOutcome {
            job: json!({"last_delivery_queued":true,"_notification_all_targets_suppressed":true}),
            success: true,
            should_deliver: true,
            delivery_error: Some("bad".into()),
            ..Default::default()
        };
        assert_eq!(classify_delivery_outcome(&outcome, "slack"), "failed");
        outcome.delivery_error = None;
        assert_eq!(classify_delivery_outcome(&outcome, "slack"), "queued");
        fail_empty_response(&mut outcome, " ");
        assert_eq!(outcome.error.as_deref(), Some(EMPTY_RESPONSE_ERROR));
    }
    #[test]
    fn timeout_disables_siblings_and_delays_teardown() {
        let db = BoundedCronSessionDb::new(Arc::new(()), Duration::from_millis(20));
        let sibling = db.beside(Arc::new(()));
        let (release, wait) = mpsc::channel();
        assert!(db
            .call("end", move |_| {
                wait.recv().unwrap();
                Ok(())
            })
            .is_err());
        assert!(sibling.call("close", |_| Ok(())).is_err());
        let (done, rx) = mpsc::channel();
        assert!(sibling
            .defer_until_settled(Box::new(move || done.send(()).unwrap()))
            .is_ok());
        assert!(rx.try_recv().is_err());
        release.send(()).unwrap();
        rx.recv_timeout(Duration::from_secs(3)).unwrap();
    }
}
