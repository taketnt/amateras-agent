//! Merge authored definitions without replacing scheduler-owned state.
//! The store owns cross-process locking, schedule parsing and job persistence.
use super::{
    jobs_normalize::{truthy, TOOLSETS_DEFAULTED},
    jobs_time::{normalize_timezone, now_epoch, prune_inherited_knobs, utc_iso},
    quota_hold::clear_state,
};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fmt::Write,
    fs::{self, OpenOptions},
    io,
    path::{Path, PathBuf},
};

pub const JOB_DEFINITION_FIELDS: &[&str] = &[
    "name",
    "prompt",
    "skills",
    "skill",
    "model",
    "provider",
    "base_url",
    "script",
    "no_agent",
    "monitor_script",
    "monitor_url",
    "context_from",
    "schedule",
    "schedule_display",
    "deliver",
    "origin",
    "enabled_toolsets",
    TOOLSETS_DEFAULTED,
    "workdir",
    "attach_to_session",
    "reasoning_effort",
    "failure_deliver",
    "timezone",
    "grace_minutes",
    "jitter_seconds",
    "catch_up",
    "wrap_response",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DraftError {
    Conflict(&'static str),
    Invalid(String),
    Store(String),
}
impl From<String> for DraftError {
    fn from(s: String) -> Self {
        Self::Store(s)
    }
}

pub fn retired_draft(cron_dir: &Path, draft_id: &str) -> PathBuf {
    cron_dir.join(format!(
        ".retired-draft-{:x}",
        Sha256::digest(draft_id.as_bytes())
    ))
}

/// Caller holds the job-store lock. An empty marker becomes visible atomically
/// on exclusive creation. Never follow an existing link or truncate a file.
pub fn retire_paused_drafts(
    cron_dir: &Path,
    jobs: Option<&[Value]>,
    removed_ids: &BTreeSet<String>,
) -> io::Result<()> {
    let jobs = jobs.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "Cannot verify deleted draft keys in a corrupt cron store.",
        )
    })?;
    for job in jobs {
        if !job["id"]
            .as_str()
            .is_some_and(|id| removed_ids.contains(id))
        {
            continue;
        }
        let Some(id) = job["paused_draft"]["id"].as_str() else {
            continue;
        };
        let path = retired_draft(cron_dir, id);
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        match opts.open(&path) {
            Ok(file) => file.sync_all()?,
            Err(e)
                if e.kind() == io::ErrorKind::AlreadyExists
                    && fs::symlink_metadata(&path)?.is_file() => {}
            Err(e) => return Err(e),
        }
        #[cfg(unix)]
        fs::File::open(cron_dir)?.sync_all()?;
    }
    Ok(())
}

// Paused receipts compare Python's sorted, ASCII-escaped JSON including spaces.
fn digest_input(v: &Value, canonical_dumps: fn(&Value) -> String) -> String {
    match v {
        Value::Object(obj) => {
            let mut items = obj.iter().collect::<Vec<_>>();
            items.sort_unstable_by_key(|(key, _)| *key);
            format!(
                "{{{}}}",
                items
                    .into_iter()
                    .map(|(k, v)| format!(
                        "{}: {}",
                        digest_input(&json!(k), canonical_dumps),
                        digest_input(v, canonical_dumps)
                    ))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }
        Value::Array(a) => format!(
            "[{}]",
            a.iter()
                .map(|v| digest_input(v, canonical_dumps))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Value::String(_) => {
            let mut text = String::new();
            for c in v.to_string().chars() {
                if c <= '~' {
                    text.push(c)
                } else {
                    for unit in c.encode_utf16(&mut [0; 2]) {
                        write!(text, "\\u{unit:04x}").unwrap();
                    }
                }
            }
            text
        }
        _ => canonical_dumps(v),
    }
}

pub trait JobSchedule {
    fn parse_schedule(&self, schedule: &str, job: &Value) -> Result<Value, String>;
    fn apply_schedule_update(
        &self,
        job: &mut Value,
        updates: &Value,
        label: &str,
    ) -> Result<(), String>;
}

pub trait JobStore: JobSchedule {
    fn cron_dir(&self) -> &Path;
    /// Obtain the requested fire fence before the job store lock. Refuse a
    /// process-local fallback. The returned guard releases both on drop.
    fn lock_jobs(&self, fire_fence: Option<&str>) -> Result<Box<dyn DropGuard + '_>, String>;
    fn load_jobs(&self) -> Result<Vec<Value>, String>;
    fn save_jobs(&self, jobs: &[Value]) -> Result<(), String>;
    fn create_job(&self, fields: &Value, receipt: &Value) -> Result<Value, String>;
}
pub trait DropGuard {}
impl<T> DropGuard for T {}

pub fn create_paused_draft(
    store: &impl JobStore,
    draft_id: &str,
    fields: &Value,
    canonical_dumps: fn(&Value) -> String,
) -> Result<Value, DraftError> {
    if fields["paused"] != true {
        return Err(DraftError::Invalid(
            "Paused creation requires paused=true.".into(),
        ));
    }
    let receipt = json!({"id":draft_id,"digest":format!("{:x}",Sha256::digest(digest_input(fields,canonical_dumps).as_bytes()))});
    let _guard = store.lock_jobs(Some("paused-drafts"))?;
    for job in store.load_jobs()? {
        let saved = &job["paused_draft"];
        if saved["id"] != draft_id {
            continue;
        }
        if saved != &receipt
            || truthy(&job["enabled"])
            || job["state"] != "paused"
            || truthy(&job["next_run_at"])
        {
            return Err(DraftError::Conflict(
                "This routine was already saved. Open it in Routines to review or edit it.",
            ));
        }
        return Ok(job);
    }
    match fs::symlink_metadata(retired_draft(store.cron_dir(), draft_id)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => store
            .create_job(fields, &receipt)
            .map_err(DraftError::Store),
        Err(e) => Err(DraftError::Store(e.to_string())),
        Ok(_) => Err(DraftError::Conflict(
            "This routine was deleted. Start a new draft to create another routine.",
        )),
    }
}

pub fn merge_job_definition(
    local: &Value,
    authored: &Value,
    scheduler: &impl JobSchedule,
) -> Result<Value, String> {
    let mut merged = local.clone();
    let obj = merged.as_object_mut().ok_or("expected a job record")?;
    if !authored.is_object() {
        return Err("expected a job definition".into());
    }
    for &key in JOB_DEFINITION_FIELDS {
        if let Some(value) = authored.get(key) {
            obj.insert(key.into(), value.clone());
        } else {
            obj.remove(key);
        }
    }
    merged["repeat"] = json!({"completed":local["repeat"].get("completed").cloned().unwrap_or(json!(0)),"times":authored["repeat"]["times"]});
    if merged.get("timezone").is_some() {
        merged["timezone"] = json!(normalize_timezone(&merged["timezone"])?);
        prune_inherited_knobs(&mut merged);
    }
    if let Some(schedule) = merged["schedule"].as_str() {
        merged["schedule"] = scheduler.parse_schedule(schedule, &merged)?;
    }
    if local["schedule"] != merged["schedule"] || local["timezone"] != merged["timezone"] {
        merged.as_object_mut().unwrap().remove("pending_slot");
        clear_state(&mut merged);
        if super::jobs::is_job_runnable(&merged) {
            let mut updates = json!({"schedule":merged["schedule"]});
            if let Some(display) = authored.get("schedule_display") {
                updates["schedule_display"] = display.clone();
            }
            let label = merged["id"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or("imported job")
                .to_owned();
            scheduler.apply_schedule_update(&mut merged, &updates, &label)?;
        } else {
            merged["next_run_at"] = Value::Null;
        }
    }
    Ok(merged)
}

pub fn import_job_definitions(
    store: &impl JobStore,
    shipped: &Map<String, Value>,
    paused_reason: &str,
) -> Result<(), String> {
    let now = utc_iso(now_epoch());
    let _guard = store.lock_jobs(None)?;
    let mut pending = shipped.clone();
    let mut result = Vec::new();
    let merge = |local: &Value, authored: &Value| {
        let name = authored["name"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| local["id"].as_str())
            .unwrap_or("");
        merge_job_definition(local, authored, store).map_err(|e| format!("cron job '{name}': {e}"))
    };
    for job in store.load_jobs()? {
        if let Some(incoming) = job["id"].as_str().and_then(|id| pending.remove(id)) {
            result.push(merge(&job, &incoming)?);
        } else {
            result.push(job)
        }
    }
    for (id, incoming) in pending {
        let seed = json!({"id":id,"enabled":false,"state":"paused","paused_at":now,"paused_reason":paused_reason,"created_at":now,"next_run_at":null});
        result.push(merge(&seed, &incoming)?);
    }
    store.save_jobs(&result)
}
crate::native::failure::named! {
    PausedDraftConflict: ["ValueError", "Exception"],
}

crate::native::inputs::fields! {
    @module result_inputs;
    Job {
        enabled,
        id,
        next_run_at,
        paused_draft,
        state,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Fields {
        paused,
    }
    Receipt {
        id,
    }
}

crate::native::inputs::required! {
    Merged {
        schedule,
        timezone,
    }
    Receipt {
        id,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Merged {
        timezone ["timezone"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Job {
        enabled_or_state ["enabled", "state"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Local {
        id,
        schedule,
        timezone,
    }
    Merged {
        id || "imported job",
        schedule,
        timezone,
    }
    Saved {
        id,
    }
}

crate::native::inputs::edits! {
    Merged {
        pop_pending_slot remove ["pending_slot"] => null,
    }
}

crate::native::inputs::assign! {
    Merged {
        set_next_run_at ["next_run_at"] => null,
        set_repeat ["repeat"],
        set_schedule ["schedule"],
        set_timezone ["timezone"],
    }
    Updates {
        set_schedule_display ["schedule_display"],
    }
}

crate::native::inputs::checks! {
    Fields {
        paused_is_not_true ["paused"] ne => true,
    }
    Job {
        state_is_not_paused ["state"] ne => "paused",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Schedule;
    impl JobSchedule for Schedule {
        fn parse_schedule(&self, s: &str, _: &Value) -> Result<Value, String> {
            Ok(json!({"kind":"cron","expr":s}))
        }
        fn apply_schedule_update(&self, job: &mut Value, _: &Value, _: &str) -> Result<(), String> {
            job["next_run_at"] = json!("next");
            Ok(())
        }
    }
    #[test]
    fn authored_edits_keep_completed_count_and_reset_stale_schedule() {
        let local = json!({"id":"a","enabled":false,"state":"paused","repeat":{"completed":2},"pending_slot":1,"quota_hold_until":1,"next_run_at":"stale","script":"obsolete"});
        let incoming = json!({"id":"b","enabled":true,"repeat":{"times":5,"completed":0},"schedule":"1 * * * *","timezone":""});
        let result = merge_job_definition(&local, &incoming, &Schedule).unwrap();
        assert_eq!(result["id"], "a");
        assert_eq!(result["enabled"], false);
        assert_eq!(result["next_run_at"], Value::Null);
        for key in ["script", "pending_slot", "quota_hold_until", "timezone"] {
            assert!(result.get(key).is_none())
        }
        assert_eq!(result["repeat"], json!({"completed":2,"times":5}));
    }
    #[test]
    fn digest_serialization_and_durable_tombstone() {
        let fields = json!({"prompt":"雪","paused":true});
        assert_eq!(
            digest_input(&fields, Value::to_string),
            r#"{"paused": true, "prompt": "\u96ea"}"#
        );
        let dir = std::env::temp_dir().join(format!("amateras-draft-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let ids = BTreeSet::from(["removed".into()]);
        let jobs = [json!({"id":"removed","paused_draft":{"id":"../external"}})];
        assert!(retire_paused_drafts(&dir, None, &ids).is_err());
        for _ in 0..2 {
            retire_paused_drafts(&dir, Some(&jobs), &ids).unwrap();
        }
        let marker = retired_draft(&dir, "../external");
        assert_eq!(marker.parent(), Some(dir.as_path()));
        assert_eq!(fs::metadata(&marker).unwrap().len(), 0);
        fs::remove_file(marker).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
