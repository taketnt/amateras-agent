//! Admission-backed cron sessions. No ticker, execution or delivery starts implicitly.
use crate::persistence::{
    authority::{
        admissions::*,
        bindings::{cron_request_id, local_session_id},
        vocabulary::CRON_PRINCIPAL_ID,
    },
    core::errors::{AuthorityRefusal, PersistenceError},
};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Weak},
};

pub struct Owners<T>(HashMap<PathBuf, (u32, Weak<T>)>);
impl<T> Default for Owners<T> {
    fn default() -> Self {
        Self(HashMap::new())
    }
}
impl<T> Owners<T> {
    pub fn bind_owner(&mut self, home: &Path, owner: &Arc<T>) -> std::io::Result<()> {
        self.0.insert(
            home.canonicalize()?,
            (std::process::id(), Arc::downgrade(owner)),
        );
        Ok(())
    }
    pub fn owner_for_home(&self, home: &Path) -> Option<Arc<T>> {
        let (pid, owner) = self.0.get(&home.canonicalize().ok()?)?;
        if *pid != std::process::id() {
            return None;
        }
        owner.upgrade()
    }
    pub fn unbind_owner(&mut self, home: &Path, owner: &Arc<T>) {
        if let Ok(key) = home.canonicalize() {
            if self
                .0
                .get(&key)
                .is_some_and(|(_, weak)| weak.ptr_eq(&Arc::downgrade(owner)))
            {
                self.0.remove(&key);
            }
        }
    }
}
pub fn scheduler_execution_id<'a>(job: &str, request: &'a str) -> &'a str {
    request
        .strip_prefix(&cron_request_id(job, ""))
        .unwrap_or(request)
}
pub fn refuses_input(source: &Value, row: &Value, policy: &Value) -> bool {
    if policy["source"] != "cron" {
        return false;
    }
    let Some(data) = policy["request_json"]
        .as_str()
        .and_then(|s| serde_json::from_str::<Value>(s).ok())
    else {
        return true;
    };
    let prompt = data["extra_prompt"].as_str().unwrap_or_default();
    row["payload"] != json!({"text":prompt})
        || row["request_id"] != data["request_id"]
        || source["user_id"] != CRON_PRINCIPAL_ID
        || row["principal_id"] != source["user_id"]
}
pub fn read_only_surface() -> Value {
    json!({"layer":"gateway","code":"cron_session_read_only","retryable":false})
}
fn refusal(reason: &str) -> PersistenceError {
    AuthorityRefusal::new(reason).into()
}

pub struct CronAuthority<'a> {
    pub profile: &'a str,
    pub actor_profile: &'a str,
    pub capabilities: &'a [&'a str],
    pub serving: bool,
    pub epoch: i64,
}
pub trait CronHost {
    fn authorize(&self, operation: &str, sid: &str) -> ResultRow<()>;
    /// Return the owner-bound request JSON. Create a frozen policy only on submission.
    fn frozen_request(
        &self,
        sid: &str,
        request: &str,
        params: &Value,
        create: bool,
    ) -> ResultRow<Value>;
    fn interrupt(&self, admission: &str) -> ResultRow<()>;
    fn progress(&self, _execution: &str) -> Option<f64> {
        None
    }
}

pub fn operation(
    store: &impl AdmissionRepository,
    host: &impl CronHost,
    auth: &CronAuthority<'_>,
    name: &str,
    params: &Value,
    gate: AdmissionGate<'_>,
) -> ResultRow<Value> {
    if auth.profile != auth.actor_profile || auth.profile.is_empty() {
        return Err(refusal("profile_mismatch"));
    }
    if !auth.serving {
        return Err(refusal("runtime_coordination_required"));
    }
    if !["session:create", "session:submit", "session:control"]
        .iter()
        .all(|v| auth.capabilities.contains(v))
    {
        return Err(refusal("permission_denied"));
    }
    let invalid = || refusal("invalid_params");
    let obj = params.as_object().ok_or_else(invalid)?;
    let field = |k: &str| {
        params[k]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(invalid)
    };
    let mut frozen = None;
    let (sid, row) = match name {
        "submit" | "recover" => {
            let (job, run) = (field("job_id")?, field("request_id")?);
            if obj.len() != 3
                || !obj.contains_key("extra_prompt")
                || !(params["extra_prompt"].is_null() || params["extra_prompt"].is_string())
                || run.chars().count() > 256
                || run.contains(':')
            {
                return Err(invalid());
            }
            let request = cron_request_id(job, run);
            let sid = local_session_id(auth.profile, CRON_PRINCIPAL_ID, &request).0;
            host.authorize(name, &sid)?;
            let prior = if name == "recover" {
                let found = store
                    .list(&sid, false)?
                    .into_iter()
                    .find(|r| r.request_id == request && r.principal_id == CRON_PRINCIPAL_ID);
                if found.is_none() {
                    return Ok(json!({"status":"missing","result":null}));
                }
                found
            } else {
                None
            };
            let saved = host.frozen_request(&sid, &request, params, name == "submit")?;
            if saved["extra_prompt"] != params["extra_prompt"]
                || saved["request_id"] != request
                || saved["cron_job"]["id"] != job
                || saved["cron_job"]["no_agent"] == true
            {
                return Err(refusal("admission_conflict"));
            }
            if let Some(row) = prior {
                frozen = Some(saved["cron_job"].clone());
                (sid, row)
            } else {
                let mut payload = Object::new();
                payload.insert(
                    "text".into(),
                    json!(params["extra_prompt"].as_str().unwrap_or_default()),
                );
                let (record, _) = store.admit(Admit {
                    epoch: auth.epoch,
                    principal_id: CRON_PRINCIPAL_ID,
                    session_id: &sid,
                    request_id: &request,
                    payload: &payload,
                    intent: AdmissionIntent::Queue,
                    gate,
                    replaces: None,
                    supersedes: None,
                    api_target: None,
                    rewrite: None,
                    hosted: None,
                    fold: None,
                    resumes_hold: false,
                    inherits_hold_from: None,
                    hold_result: None,
                })?;
                return Ok(json!({"session_id":sid,"admission_id":record.admission_id}));
            }
        }
        "status" | "cancel" if obj.len() == 2 => {
            let sid = field("session_id")?;
            host.authorize(name, sid)?;
            (
                sid.to_string(),
                store
                    .get(field("admission_id")?)?
                    .ok_or_else(|| refusal("permission_denied"))?,
            )
        }
        _ => return Err(invalid()),
    };
    if row.target_session_id != sid || row.principal_id != CRON_PRINCIPAL_ID {
        return Err(refusal("permission_denied"));
    }
    if name == "cancel" {
        let state = if row.status == AdmissionStatus::Queued {
            store.cancel(auth.epoch, &row.admission_id)?.status
        } else {
            row.status
        };
        if state == AdmissionStatus::Started {
            host.interrupt(&row.admission_id)?;
        }
        return Ok(json!({"ok":true}));
    }
    let mut out = json!({"status":row.status.as_str(),"result":null,"job_flags":{},
        "progress_at":host.progress(row.request_id.rsplit(':').next().unwrap_or(""))});
    if row.status == AdmissionStatus::Terminal {
        let saved = store
            .settled_result(&row.admission_id, None, None)?
            .and_then(|v| v.result)
            .map(Value::Object)
            .unwrap_or(Value::Null);
        let body = &saved["result"];
        out["result"] = if body["cron_result"].is_null() {
            json!([
                false,
                "",
                "",
                row.outcome.as_deref().unwrap_or("unknown_execution")
            ])
        } else {
            body["cron_result"].clone()
        };
        if body["cron_job_flags"].is_object() {
            out["job_flags"] = body["cron_job_flags"].clone();
        }
    }
    if let Some(job) = frozen {
        out["job"] = job;
        out["session_id"] = json!(sid);
        out["admission_id"] = json!(row.admission_id);
    }
    Ok(out)
}

pub const ORDERED_RUN_JOB_FLAGS: &[&str] = &[
    "_model_unreachable",
    "_session_storage_busy",
    "_quota_hold_seconds",
];

crate::native::inputs::fields! {
    @module result_inputs;
    Job {
        name,
        no_agent,
        workdir,
    }
    Row {
        outcome || "unknown_execution",
    }
}

crate::native::inputs::required! {
    Data {
        cron_job,
        extra_prompt,
        request_id,
    }
    Frozen {
        cron_job,
        extra_prompt,
    }
    Job {
        id,
        workdir,
    }
    Params {
        admission_id,
        extra_prompt,
        job_id,
        request_id,
        session_id,
    }
    Ref {
        session_id,
    }
    Row {
        admission_id,
        payload,
        principal_id,
        request_id,
        status,
        target_session_id,
    }
    Saved {
        result,
    }
}

crate::native::inputs::assign! {
    Launch {
        set_cwd ["cwd"],
    }
    State {
        set_job ["job"],
    }
}

crate::native::inputs::checks! {
    Job {
        has_workdir ["workdir"] truthy,
    }
}
