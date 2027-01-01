//! Stored scheduler state and the effective operator-facing state.
use super::jobs_normalize::{truthy, value_text};
use serde_json::Value;

pub fn coerce_job_text(value: &Value, fallback: &str) -> String {
    if value.is_null() {
        fallback.to_owned()
    } else {
        value_text(value)
    }
}
pub fn has_pause_marker(job: &Value) -> bool {
    coerce_job_text(&job["state"], "").trim() == "paused" || truthy(&job["paused_at"])
}
pub fn is_job_runnable(job: &Value) -> bool {
    job.get("enabled").is_none_or(truthy) && !has_pause_marker(job)
}
pub fn effective_job_state(job: &Value) -> String {
    let stored = coerce_job_text(&job["state"], "");
    let stored = stored.trim();
    if matches!(stored, "completed" | "error") {
        return stored.into();
    }
    if !job.get("enabled").is_none_or(truthy) {
        if stored.is_empty() || has_pause_marker(job) {
            return "paused".into();
        }
    } else if stored.is_empty() || has_pause_marker(job) {
        return "scheduled".into();
    }
    stored.into()
}
pub fn is_terminal_job(job: &Value) -> bool {
    matches!(job["state"].as_str(), Some("completed" | "error"))
}

pub use creation::{
    build_job, build_job_for_home, build_job_with_config, normalize_reasoning_effort,
    normalize_repeat_value, normalize_workdir, EMPTY_PAYLOAD_ERROR,
};

mod creation {
    use super::{coerce_job_text, compute_next_run, parse_schedule, truthy, value_text, Value};
    use crate::cron::{
        job_args::canonical_skills,
        jobs_invariants::{
            validate_job_mode_invariants, validate_pause_options, validate_schedule_knobs,
        },
        jobs_model_pin::{main_model_pin, ModelPinConfig},
        jobs_normalize::{
            normalize_base_url, normalize_context_from, normalize_enabled_toolsets,
            normalize_failure_deliver, normalize_job_optional_text,
        },
        jobs_time::{
            normalize_grace_minutes, normalize_jitter_seconds, normalize_timezone, utc_iso,
        },
        jobs_tristate::{normalize_catch_up, normalize_wrap_response},
        lifecycle_guard::check_gateway_lifecycle,
        scheduler_script::resolve_script_path,
    };
    use serde_json::json;
    use std::path::{Path, PathBuf};

    pub const EMPTY_PAYLOAD_ERROR: &str = "Cron job has nothing to run: the prompt is blank and no script or skill(s) are set. Provide a prompt, a script, or at least one skill.";

    pub fn normalize_repeat_value(value: &Value) -> Result<Option<i64>, String> {
        let invalid = || "Invalid repeat value: use an integer, 'forever', or 'once'.".to_string();
        let count = match value {
            Value::Null => return Ok(None),
            Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
                "" | "forever" | "infinite" | "inf" | "none" => return Ok(None),
                "once" | "one" | "1x" => 1,
                token => token.parse::<i64>().map_err(|_| invalid())?,
            },
            Value::Number(n) => {
                if let Some(integer) = n.as_i64() {
                    integer
                } else {
                    let number = n.as_f64().ok_or_else(invalid)?;
                    if number >= 9_223_372_036_854_775_808.0 {
                        return Err(invalid());
                    }
                    if number <= 0.0 {
                        return Ok(None);
                    }
                    return Ok(Some(number.trunc() as i64));
                }
            }
            Value::Bool(b) => {
                if *b {
                    1
                } else {
                    0
                }
            }
            _ => return Err(invalid()),
        };
        Ok((count > 0).then_some(count))
    }

    pub fn normalize_reasoning_effort(value: &Value) -> Result<Option<String>, String> {
        let text = coerce_job_text(value, "").trim().to_ascii_lowercase();
        match text.as_str() {
            "" => Ok(None),
            "false" | "disabled" => Ok(Some("none".into())),
            "none" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max" | "ultra" => Ok(Some(text)),
            _ => Err("Invalid reasoning_effort. Valid levels: none, minimal, low, medium, high, xhigh, max, ultra.".into()),
        }
    }

    pub fn normalize_workdir(value: &Value) -> Result<Option<String>, String> {
        let raw = coerce_job_text(value, "");
        let raw = raw.trim();
        if raw.is_empty() {
            return Ok(None);
        }
        let path = Path::new(raw);
        let expanded = if let Ok(rest) = path.strip_prefix("~") {
            let key = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
            PathBuf::from(std::env::var_os(key).ok_or("Cannot expand cron workdir")?).join(rest)
        } else {
            path.to_owned()
        };
        if !expanded.is_absolute() {
            return Err(format!(
                "Cron workdir must be an absolute path (got {raw:?})."
            ));
        }
        let resolved = expanded
            .canonicalize()
            .map_err(|e| format!("Cannot resolve cron workdir {}: {e}", expanded.display()))?;
        if !resolved.is_dir() {
            return Err(format!(
                "Cron workdir is not a directory: {}",
                resolved.display()
            ));
        }
        Ok(Some(
            resolved
                .to_str()
                .ok_or("Invalid cron workdir encoding")?
                .to_owned(),
        ))
    }

    /// Assemble a validated record only. The store owns approval, draft
    /// receipts, synchronization and the final write.
    pub fn build_job(fields: &Value, id: &str, now: f64) -> Result<Value, String> {
        let home = crate::amateras_constants::get_amateras_home()?;
        build_job_for_home(fields, id, now, &home)
    }

    pub fn build_job_for_home(
        fields: &Value,
        id: &str,
        now: f64,
        home: &Path,
    ) -> Result<Value, String> {
        assemble(fields, id, now, home, || {
            match std::fs::symlink_metadata(home.join("config.yaml")) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok((None, None)),
                _ => Err("cannot pin the job to the main model: effective profile configuration required".into()),
            }
        })
    }

    /// Hosts with an effective profile configuration can resolve pinned jobs
    /// without reading credentials into the persisted record.
    pub fn build_job_with_config(
        fields: &Value,
        id: &str,
        now: f64,
        home: &Path,
        config: &impl ModelPinConfig,
    ) -> Result<Value, String> {
        assemble(fields, id, now, home, || main_model_pin(home, config))
    }

    fn assemble(
        fields: &Value,
        id: &str,
        now: f64,
        home: &Path,
        pin: impl FnOnce() -> Result<(Option<String>, Option<String>), String>,
    ) -> Result<Value, String> {
        if !fields.is_object() || id.trim().is_empty() {
            return Err("Expected a job definition and nonempty id.".into());
        }
        let stamp = utc_iso(now);
        if stamp.is_empty() {
            return Err("Invalid job creation time.".into());
        }
        let paused = fields.get("paused").cloned().unwrap_or(Value::Bool(false));
        validate_pause_options(&paused, &fields["paused_reason"])?;
        let paused = paused == true;
        let timezone = normalize_timezone(&fields["timezone"])?;
        let input = fields["schedule"]
            .as_str()
            .ok_or("schedule must be a string")?;
        let schedule = parse_schedule(input, now, timezone.as_deref())?;
        let mut repeat = normalize_repeat_value(&fields["repeat"])?;
        if schedule["kind"] == "once" && repeat.is_none() {
            repeat = Some(1);
        }
        let text = |key: &str| normalize_job_optional_text(&fields[key], false);
        let mut model = text("model");
        let mut provider = text("provider");
        let script = text("script");
        let monitor_script = text("monitor_script");
        let monitor_url = text("monitor_url");
        let no_agent = truthy(&fields["no_agent"]);
        let toolsets = normalize_enabled_toolsets(&fields["enabled_toolsets"])?;
        let workdir = normalize_workdir(&fields["workdir"])?;
        let grace = normalize_grace_minutes(&fields["grace_minutes"])?;
        let jitter = normalize_jitter_seconds(&fields["jitter_seconds"])?;
        let catch_up = normalize_catch_up(&fields["catch_up"])?;
        let wrap_response = normalize_wrap_response(&fields["wrap_response"])?;
        let reasoning = normalize_reasoning_effort(&fields["reasoning_effort"])?;
        validate_job_mode_invariants(
            monitor_script.as_deref(),
            monitor_url.as_deref(),
            no_agent,
            script.as_deref(),
            &home.join("scripts"),
        )?;
        validate_schedule_knobs(&schedule, &json!(timezone), &json!(grace))?;
        let prompt = coerce_job_text(&fields["prompt"], "").trim().to_owned();
        let skills = canonical_skills(&fields["skill"], &fields["skills"]);
        if prompt.is_empty() && script.is_none() && skills.is_empty() {
            return Err(EMPTY_PAYLOAD_ERROR.into());
        }
        let script_path = script
            .as_deref()
            .map(|name| resolve_script_path(home, name))
            .transpose()?;
        check_gateway_lifecycle(Some(&prompt), script_path.as_deref()).map_err(|e| e.0)?;
        if let Some(name) = &monitor_script {
            let path = resolve_script_path(home, name)?;
            check_gateway_lifecycle(None, Some(&path)).map_err(|e| e.0)?;
        }

        let label = if !prompt.is_empty() {
            prompt.as_str()
        } else if let Some(first) = skills.first() {
            first.as_str()
        } else if no_agent {
            script.as_deref().unwrap_or("cron job")
        } else {
            "cron job"
        };
        let name = fields
            .get("name")
            .filter(|v| truthy(v))
            .map(value_text)
            .unwrap_or_else(|| label.chars().take(50).collect::<String>().trim().to_owned());
        if truthy(&fields["pinned"]) && model.is_none() {
            (provider, model) = pin()?;
        }
        let next = compute_next_run(&schedule, now, timezone.as_deref());
        if schedule["kind"] == "once" && next.is_none() {
            let requested = schedule["run_at"].as_str().unwrap_or(input);
            return Err(format!("Requested one-shot time {requested} is outside the grace window and cannot be scheduled."));
        }
        let origin = &fields["origin"];
        let deliver = fields
            .get("deliver")
            .filter(|v| !v.is_null())
            .cloned()
            .unwrap_or_else(|| Value::from(if truthy(origin) { "origin" } else { "local" }));
        let paused_reason = paused.then(|| {
            text("paused_reason")
                .unwrap_or_else(|| "Created paused; awaiting operator approval.".into())
        });
        let mut job = json!({
            "id": id,
            "name": name,
            "prompt": prompt,
            "skills": skills,
            "skill": skills.first(),
            "model": model,
            "provider": provider,
            "base_url": normalize_base_url(&fields["base_url"]),
            "script": script,
            "no_agent": no_agent,
            "monitor_script": monitor_script,
            "monitor_url": monitor_url,
            "monitor_state": null,
            "context_from": normalize_context_from(&fields["context_from"]),
            "schedule": schedule,
            "schedule_display": schedule.get("display").cloned().unwrap_or_else(|| input.into()),
            "repeat": {"times":repeat, "completed":0},
        });
        let state = json!({
            "enabled": !paused,
            "state": if paused { "paused" } else { "scheduled" },
            "paused_at": paused.then_some(&stamp),
            "paused_reason": paused_reason,
            "created_at": stamp,
            "next_run_at": if paused { None } else { next },
            "last_run_at": null,
            "last_status": null,
            "last_error": null,
            "last_delivery_error": null,
            "last_delivery_unverified": null,
            "last_failure": null,
            "failure_streak": 0,
            "deliver": deliver,
            "origin": origin,
            "enabled_toolsets": toolsets,
            "workdir": workdir
        });
        job.as_object_mut()
            .unwrap()
            .extend(state.as_object().unwrap().clone());
        for (key, value) in [
            (
                "attach_to_session",
                json!(fields["attach_to_session"].as_bool()),
            ),
            ("reasoning_effort", json!(reasoning)),
            (
                "failure_deliver",
                json!(normalize_failure_deliver(&fields["failure_deliver"])),
            ),
            ("interpreter", json!(text("interpreter"))),
            ("timezone", json!(timezone)),
            ("grace_minutes", json!(grace)),
            ("jitter_seconds", json!(jitter)),
            ("catch_up", json!(catch_up)),
            ("wrap_response", json!(wrap_response)),
            ("owner_plugin", fields["owner_plugin"].clone()),
        ] {
            if !value.is_null() {
                job[key] = value;
            }
        }
        Ok(job)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn build(fields: Value) -> Result<Value, String> {
            build_job_for_home(&fields, "job1", 1_700_000_000.0, Path::new("."))
        }

        #[test]
        fn normalized_record_preserves_explicit_zero_false_and_empty_allowlist() {
            let job = build(json!({
                "prompt":"  daily summary  ", "schedule":"0 8 * * *",
                "skills":[" digest ", "digest","report"], "skill":"old",
                "enabled_toolsets":[], "wrap_response":false, "catch_up":false,
                "attach_to_session":false, "reasoning_effort":" disabled ",
                "grace_minutes":0, "jitter_seconds":0, "base_url":" https://example.org/v1/// ",
                "failure_deliver":[" slack ", "local"], "context_from":" prior ",
                "repeat":"3", "origin":{"platform":"slack"},
                "last_error":"forged", "enabled":false
            }))
            .unwrap();
            assert_eq!(job["deliver"], "origin");
            assert_eq!(job["prompt"], "daily summary");
            assert_eq!(job["skills"], json!(["digest", "report"]));
            assert_eq!(job["skill"], "digest");
            assert_eq!(job["repeat"], json!({"times":3,"completed":0}));
            assert_eq!(job["enabled_toolsets"], json!([]));
            assert_eq!(job["reasoning_effort"], "none");
            assert_eq!(job["base_url"], "https://example.org/v1");
            assert_eq!(job["context_from"], json!(["prior"]));
            assert_eq!(job["failure_deliver"], "slack,local");
            assert_eq!(job["grace_minutes"], 0);
            assert!(job.get("jitter_seconds").is_none());
            for k in ["attach_to_session", "catch_up", "wrap_response"] {
                assert_eq!(job[k], false);
            }
            assert!(job["last_error"].is_null());
            assert_eq!(job["enabled"], true);
        }

        #[test]
        fn paused_record_does_not_schedule_or_accept_internal_state() {
            let job = build(
                json!({"schedule":"every 30m","skill":"weekly","paused":true,
                "repeat":"forever", "paused_reason":"  ", "paused_draft":{"id":"forged"}}),
            )
            .unwrap();
            assert_eq!(job["name"], "weekly");
            assert_eq!(job["state"], "paused");
            assert_eq!(job["enabled"], false);
            assert_eq!(job["deliver"], "local");
            assert_eq!(job["created_at"], job["paused_at"]);
            assert_eq!(
                job["paused_reason"],
                "Created paused; awaiting operator approval."
            );
            assert!(job["repeat"]["times"].is_null());
            assert!(job["next_run_at"].is_null());
            assert!(job.get("paused_draft").is_none());
            assert!(job.get("wrap_response").is_none());
        }

        #[test]
        fn reject_invalid_fields_and_inactive_one_shots() {
            for invalid in [
                json!({"prompt":"  "}),
                json!({"paused_reason":"no"}),
                json!({"paused":"false"}),
                json!({"repeat":"twice"}),
                json!({"catch_up":"false"}),
                json!({"wrap_response":1}),
                json!({"grace_minutes":0}),
                json!({"enabled_toolsets":"search"}),
                json!({"no_agent":true}),
                json!({"reasoning_effort":"typo"}),
                json!({"monitor_script":"m","monitor_url":"https://example.org"}),
                json!({"workdir":"relative"}),
                json!({"prompt":"amateras gateway restart"}),
                json!({"schedule":"2000-01-01T00:00:00Z","paused":true}),
            ] {
                let mut fields = json!({"prompt":"report","schedule":"every 30m"});
                fields
                    .as_object_mut()
                    .unwrap()
                    .extend(invalid.as_object().unwrap().clone());
                assert!(build(fields).is_err(), "{invalid}");
            }
        }

        #[test]
        fn repeat_aliases_and_effort_levels() {
            for value in [json!(-7), json!(0), json!(" INF "), Value::Null] {
                assert_eq!(normalize_repeat_value(&value), Ok(None));
            }
            for value in [json!("one"), json!("ONCE"), json!("1x")] {
                assert_eq!(normalize_repeat_value(&value), Ok(Some(1)));
            }
            assert_eq!(
                normalize_reasoning_effort(&json!(false))
                    .unwrap()
                    .as_deref(),
                Some("none")
            );
        }
    }
}

pub use local_store::{
    claim_is_live, machine_id, normalize_job_record, parse_jobs_file, CronStore,
};

mod local_store {
    use super::{coerce_job_text, effective_job_state, is_terminal_job, truthy};
    use crate::cron::{
        cancellation::cancel_run,
        constants::is_recurring,
        executions::{Execution, Ledger},
        extra_fire,
        job_args::canonical_skills,
        job_definition::{retire_paused_drafts, DropGuard, JobSchedule, JobStore},
        jobs_time::{now_epoch, parse_aware, utc_iso},
        notepad::Notepad,
    };
    use rusqlite::{Connection, OpenFlags};
    use serde_json::{json, Value};
    use std::{
        cell::RefCell,
        collections::{BTreeSet, HashMap},
        fs::{self, File, OpenOptions},
        io::{self, Write},
        path::{Path, PathBuf},
        rc::{Rc, Weak},
        time::Duration,
    };

    fn error(e: impl std::fmt::Display) -> String {
        e.to_string()
    }

    fn escape_controls(raw: &str) -> String {
        let (mut quoted, mut escaped) = (false, false);
        let mut out = String::with_capacity(raw.len());
        for c in raw.chars() {
            if quoted && !escaped && c < ' ' {
                out.push_str(&format!("\\u{:04x}", c as u32));
                continue;
            }
            if !escaped && c == '"' {
                quoted = !quoted;
            }
            escaped = !escaped && c == '\\';
            out.push(c);
        }
        out
    }

    pub fn parse_jobs_file(raw: &str) -> Result<(Vec<Value>, bool), String> {
        let raw = raw.strip_prefix('\u{feff}').unwrap_or(raw);
        let (data, mut repair) = match serde_json::from_str::<Value>(raw) {
            Ok(value) => (value, false),
            Err(_) => (
                serde_json::from_str(&escape_controls(raw))
                    .map_err(|e| format!("Cron database corrupted and unrepairable: {e}"))?,
                true,
            ),
        };
        let mut rows = match data {
            Value::Object(mut root) => match root.remove("jobs") {
                None => Vec::new(),
                Some(Value::Array(list)) => list,
                Some(Value::Object(map)) => {
                    repair = true;
                    map.into_iter()
                        .filter_map(|(id, mut row)| {
                            if !row.is_object() {
                                return None;
                            }
                            if !truthy(&row["id"]) {
                                row["id"] = id.into();
                            }
                            Some(row)
                        })
                        .collect()
                }
                Some(_) => return Err("Cron database corrupted: invalid jobs field".into()),
            },
            Value::Array(list) => {
                repair = true;
                list
            }
            _ => return Err("Cron database corrupted: expected a jobs object or list".into()),
        };
        let original = rows.len();
        rows.retain(Value::is_object);
        repair |= original != rows.len();
        for row in &mut rows {
            if !row["repeat"].is_null() && !row["repeat"].is_object() {
                return Err("Cron database corrupted: invalid repeat field".into());
            }
            if let Some(n) = row.get_mut("repeat").and_then(|v| v.get_mut("completed")) {
                if n.as_u64().is_none() {
                    let completed = n
                        .as_str()
                        .and_then(|s| s.trim().parse::<u64>().ok())
                        .or_else(|| n.as_f64().map(|x| x as u64))
                        .unwrap_or_else(|| u64::from(*n == true));
                    *n = completed.into();
                    repair = true;
                }
            }
        }
        Ok((rows, repair))
    }

    fn first_text<'a>(values: impl IntoIterator<Item = &'a Value>) -> Option<String> {
        values
            .into_iter()
            .map(|v| coerce_job_text(v, "").trim().to_owned())
            .find(|s| !s.is_empty())
    }

    pub fn normalize_job_record(mut job: Value) -> Value {
        let skills = canonical_skills(&job["skill"], &job["skills"]);
        job["skill"] = json!(skills.first());
        job["skills"] = json!(skills);
        job["id"] = coerce_job_text(&job["id"], "unknown").into();
        job["prompt"] = coerce_job_text(&job["prompt"], "").into();
        let name = first_text([&job["name"]]).unwrap_or_else(|| {
            let source = first_text([&job["prompt"], &job["skill"], &job["script"], &job["id"]])
                .unwrap_or_else(|| "cron job".into());
            source
                .chars()
                .take(50)
                .collect::<String>()
                .trim()
                .to_string()
        });
        job["name"] = name.into();
        let schedule = &job["schedule"];
        let display = first_text([
            &job["schedule_display"],
            &schedule["display"],
            &schedule["value"],
            &schedule["expr"],
            &schedule["run_at"],
        ])
        .or_else(|| schedule.as_str().map(str::to_owned))
        .unwrap_or_else(|| "?".into());
        job["schedule_display"] = display.into();
        job["state"] = effective_job_state(&job).into();
        job
    }

    fn resolve(jobs: &[Value], reference: &str) -> Result<Option<usize>, String> {
        if reference.is_empty() {
            return Ok(None);
        }
        if let Some(i) = jobs.iter().position(|j| j["id"] == reference) {
            return Ok(Some(i));
        }
        let name = reference.to_lowercase();
        let indices: Vec<_> = jobs
            .iter()
            .enumerate()
            .filter_map(|(i, job)| {
                job["name"]
                    .as_str()
                    .is_some_and(|n| n.to_lowercase() == name)
                    .then_some(i)
            })
            .collect();
        if indices.len() > 1 {
            let ids = indices
                .iter()
                .map(|&i| coerce_job_text(&jobs[i]["id"], "unknown"))
                .collect::<Vec<_>>()
                .join(", ");
            return Err(format!("Job name '{reference}' is ambiguous — matches {} jobs: {ids}. Use the job ID instead.", indices.len()));
        }
        Ok(indices.first().copied())
    }

    /// A write transaction is used solely as a process-wide lock. The JSON file
    /// remains authoritative. SQLite releases the lock if the worker exits.
    struct Lease(Connection);
    impl Drop for Lease {
        fn drop(&mut self) {
            let _ = self.0.execute_batch("ROLLBACK");
        }
    }

    thread_local! {
        static HELD: RefCell<HashMap<PathBuf, Weak<Lease>>> = RefCell::new(HashMap::new());
    }

    fn private_file(path: &Path) -> io::Result<File> {
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        opts.open(path)
    }

    fn acquire(path: &Path) -> Result<Rc<Lease>, String> {
        if let Some(lock) = HELD.with_borrow(|m| m.get(path).and_then(Weak::upgrade)) {
            return Ok(lock);
        }
        match private_file(path) {
            Ok(_) => {}
            Err(e)
                if e.kind() == io::ErrorKind::AlreadyExists
                    && fs::symlink_metadata(path).map_err(error)?.is_file() => {}
            Err(e) => return Err(error(e)),
        }
        let db = Connection::open_with_flags(
            crate::amateras_constants::resolve_parent(path)?,
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_NOFOLLOW
                | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(error)?;
        db.busy_timeout(Duration::from_secs(30)).map_err(error)?;
        db.execute_batch("PRAGMA trusted_schema=OFF; BEGIN IMMEDIATE")
            .map_err(error)?;
        let lock = Rc::new(Lease(db));
        HELD.with_borrow_mut(|m| {
            m.retain(|_, v| v.strong_count() > 0);
            m.insert(path.to_path_buf(), Rc::downgrade(&lock));
        });
        Ok(lock)
    }

    #[derive(Clone, Debug)]
    pub struct CronStore {
        home: PathBuf,
        dir: PathBuf,
    }

    impl CronStore {
        pub fn open(home: &Path) -> Result<Self, String> {
            let mut builder = fs::DirBuilder::new();
            builder.recursive(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            builder.create(home.join("cron")).map_err(error)?;
            let home = home.canonicalize().map_err(error)?;
            let dir = home.join("cron");
            if !dir.symlink_metadata().map_err(error)?.is_dir() {
                return Err("Invalid cron directory".into());
            }
            Ok(Self { home, dir })
        }

        fn lease(&self) -> Result<Rc<Lease>, String> {
            acquire(&self.dir.join(".jobs-lock.sqlite"))
        }

        fn read(&self) -> Result<(Vec<Value>, bool), String> {
            let path = self.dir.join("jobs.json");
            match fs::symlink_metadata(&path) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok((Vec::new(), false)),
                Ok(meta) if meta.is_file() => {}
                Ok(_) => return Err("Cron database must be a regular file".into()),
                Err(e) => return Err(error(e)),
            }
            parse_jobs_file(&fs::read_to_string(path).map_err(error)?)
        }

        fn publish(&self, jobs: &[Value], removed: &BTreeSet<String>) -> Result<(), String> {
            let guard = self.lease()?;
            let file = self.dir.join("jobs.json");
            let mut rows = jobs.to_vec();
            let mut seen: BTreeSet<String> = rows
                .iter()
                .filter_map(|v| v["id"].as_str().map(str::to_owned))
                .collect();
            seen.extend(removed.iter().cloned());
            if !removed.is_empty() {
                let (old, _) = self.read()?;
                retire_paused_drafts(&self.dir, Some(&old), removed).map_err(error)?;
            }
            for _ in 0..=5 {
                for row in self.read()?.0 {
                    if row["id"]
                        .as_str()
                        .is_some_and(|id| !id.is_empty() && seen.insert(id.into()))
                    {
                        rows.push(row);
                    }
                }
                let nonce: String = guard
                    .0
                    .query_row("SELECT lower(hex(randomblob(16)))", [], |row| row.get(0))
                    .map_err(error)?;
                let tmp = self.dir.join(format!(".jobs_{nonce}.tmp"));
                let mut output = private_file(&tmp).map_err(error)?;
                let written = (|| -> Result<bool, String> {
                    serde_json::to_writer_pretty(
                        &mut output,
                        &json!({"jobs":rows,"updated_at":utc_iso(now_epoch())}),
                    )
                    .map_err(error)?;
                    output.flush().map_err(error)?;
                    output.sync_all().map_err(error)?;
                    drop(output);
                    if self.read()?.0.iter().any(|r| {
                        r["id"]
                            .as_str()
                            .is_some_and(|id| !id.is_empty() && !seen.contains(id))
                    }) {
                        return Ok(false);
                    }
                    fs::rename(&tmp, &file).map_err(error)?;
                    #[cfg(unix)]
                    File::open(&self.dir)
                        .and_then(|d| d.sync_all())
                        .map_err(error)?;
                    Ok(true)
                })();
                if !matches!(written, Ok(true)) {
                    let _ = fs::remove_file(&tmp);
                }
                if written? {
                    return Ok(());
                }
            }
            Err("Cron database changed during every save attempt".into())
        }

        pub fn create_job(&self, fields: &Value) -> Result<Value, String> {
            self.insert_job(fields, None)
        }

        fn insert_job(&self, fields: &Value, receipt: Option<&Value>) -> Result<Value, String> {
            let guard = self.lease()?;
            let mut jobs = self.load_jobs()?;
            let id: String = guard
                .0
                .query_row("SELECT lower(hex(randomblob(6)))", [], |row| row.get(0))
                .map_err(error)?;
            if jobs.iter().any(|j| j["id"] == id) {
                return Err("Duplicate cron job id".into());
            }
            let mut job = super::build_job_for_home(fields, &id, now_epoch(), &self.home)?;
            if !valid_schedule(&job["schedule"]) {
                return Err("Invalid schedule".into());
            }
            if let Some(draft) = receipt {
                job["paused_draft"] = draft.clone();
            }
            jobs.push(job.clone());
            self.save_jobs(&jobs)?;
            Ok(job)
        }

        pub fn get_job(&self, id: &str) -> Result<Option<Value>, String> {
            Ok(self
                .load_jobs()?
                .into_iter()
                .find(|v| v["id"] == id)
                .map(normalize_job_record))
        }

        pub fn resolve_job_ref(&self, reference: &str) -> Result<Option<Value>, String> {
            let jobs = self.load_jobs()?;
            Ok(resolve(&jobs, reference)?.map(|i| normalize_job_record(jobs[i].clone())))
        }

        pub fn list_jobs(
            &self,
            include_disabled: bool,
            include_paused: bool,
        ) -> Result<Vec<Value>, String> {
            let mut jobs: Vec<_> = self
                .load_jobs()?
                .into_iter()
                .map(normalize_job_record)
                .filter(|j| {
                    include_disabled
                        || j.get("enabled").is_none_or(truthy)
                        || (include_paused && effective_job_state(j) == "paused")
                })
                .collect();
            let ids: Vec<_> = jobs.iter().filter_map(|j| j["id"].as_str()).collect();
            let ledger = Ledger::open(&self.home).ok();
            let latest = ledger
                .as_ref()
                .and_then(|l| l.latest_executions(&ids).ok())
                .unwrap_or_default();
            let live = ledger
                .as_ref()
                .and_then(|l| l.live_executions(&ids).ok())
                .unwrap_or_default();
            for j in &mut jobs {
                let id = coerce_job_text(&j["id"], "");
                j["latest_execution"] = latest.get(&id).map_or(Value::Null, execution);
                j["live_execution"] = live.get(&id).map_or(Value::Null, execution);
            }
            Ok(jobs)
        }

        fn change(
            &self,
            reference: &str,
            apply: impl FnOnce(&mut Value) -> Result<(), String>,
        ) -> Result<Option<Value>, String> {
            let _guard = self.lease()?;
            let mut jobs = self.load_jobs()?;
            let Some(index) = resolve(&jobs, reference)? else {
                return Ok(None);
            };
            let job = &mut jobs[index];
            apply(job)?;
            let result = normalize_job_record(job.clone());
            self.save_jobs(&jobs)?;
            Ok(Some(result))
        }

        pub fn pause_job(
            &self,
            reference: &str,
            reason: Option<&str>,
            skip_missed: bool,
        ) -> Result<Option<Value>, String> {
            self.change(reference, |job| {
                reject_finished(job)?;
                job["enabled"] = false.into();
                job["state"] = "paused".into();
                job["paused_at"] = utc_iso(now_epoch()).into();
                job["paused_reason"] = json!(reason);
                if skip_missed {
                    job["skip_missed_on_resume"] = true.into();
                }
                job.as_object_mut().unwrap().remove("pending_slot");
                Ok(())
            })
        }

        pub fn resume_job(&self, reference: &str) -> Result<Option<Value>, String> {
            self.change(reference, |job| {
                reject_finished(job)?;
                let now = now_epoch();
                let skip = truthy(&job["skip_missed_on_resume"]);
                let due = |v: &Value| v.as_str().and_then(parse_aware).is_some_and(|at| at <= now);
                if skip || !is_recurring(job) || !due(&job["next_run_at"]) {
                    job["next_run_at"] = next(job, now)?;
                }
                if job["schedule"]["kind"] == "once" && skip && due(&job["next_run_at"]) {
                    return Err("Cannot resume: one-shot time is in the past".into());
                }
                if skip {
                    job["skip_missed_on_resume"] = Value::Null;
                    job["skip_missed_resumed_at"] = utc_iso(now).into();
                }
                activate(job);
                Ok(())
            })
        }

        pub fn trigger_job(
            &self,
            reference: &str,
            extra_prompt: Option<&str>,
        ) -> Result<Option<Value>, String> {
            self.change(reference, |job| {
                if is_terminal_job(job) {
                    return Err("Cannot run a terminal job. Create a new occurrence with amateras cron resume.".into());
                }
                let restore = extra_fire::restore_target(job).map(str::to_owned);
                activate(job);
                let at = utc_iso(now_epoch());
                job["manual_run_at"] = at.clone().into();
                job["next_run_at"] = at.into();
                job[extra_fire::RESTORE_KEY] = json!(restore);
                job["manual_run_prompt"] = json!(extra_prompt.filter(|s| !s.is_empty()));
                if truthy(&job["skip_missed_on_resume"]) { job["skip_missed_on_resume"] = Value::Null; }
                Ok(())
            })
        }

        pub fn remove_job(&self, reference: &str) -> Result<bool, String> {
            let _guard = self.lease()?;
            let mut jobs = self.load_jobs()?;
            let Some(i) = resolve(&jobs, reference)? else {
                return Ok(false);
            };
            let id = jobs[i]["id"].as_str().ok_or("Missing job ID")?.to_owned();
            if matches!(id.trim(), "" | "." | "..") || id.contains(['/', '\\', ':', '\0']) {
                return Err("Invalid cron job id for output path".into());
            }
            jobs.retain(|j| j["id"] != id);
            self.publish(&jobs, &BTreeSet::from([id.clone()]))?;
            if let Ok(ledger) = Ledger::open(&self.home) {
                let _ = cancel_run(&self.home, &ledger, &id, Some("job removed while running"));
            }
            let output = self.dir.join("output");
            if !output.is_symlink() {
                let path = output.join(&id);
                if path.is_dir() && !path.is_symlink() {
                    fs::remove_dir_all(path).map_err(error)?;
                }
            }
            let _ = Notepad::new(&self.home).clear_notepad(&id);
            Ok(true)
        }
    }

    fn execution(e: &Execution) -> Value {
        json!({"id":e.id,"job_id":e.job_id,"source":e.source,"process_id":e.process_id,
            "pid":e.pid,"process_started_at":e.process_started_at,"status":e.status,
            "handoff_pending":e.handoff_pending,"handoff_started_at":e.handoff_started_at,
            "claimed_at":e.claimed_at,"started_at":e.started_at,"finished_at":e.finished_at,
            "error":e.error,"delivery_outcome":e.delivery_outcome,"scheduled_instant":e.scheduled_instant,
            "progress_at":e.progress_at})
    }

    fn reject_finished(job: &Value) -> Result<(), String> {
        if is_terminal_job(job) && !(job["state"] == "error" && is_recurring(job)) {
            return Err("Job has finished and has no scheduled runs left".into());
        }
        Ok(())
    }

    fn activate(job: &mut Value) {
        job["enabled"] = true.into();
        job["state"] = "scheduled".into();
        job["paused_at"] = Value::Null;
        job["paused_reason"] = Value::Null;
        job.as_object_mut().unwrap().remove("pending_slot");
    }

    fn next(job: &Value, now: f64) -> Result<Value, String> {
        let next = super::compute_next_run(&job["schedule"], now, job["timezone"].as_str());
        if next.is_none() && job["schedule"]["kind"] == "once" {
            return Err("Requested one-shot time is in the past and cannot be scheduled.".into());
        }
        Ok(json!(next))
    }

    impl JobSchedule for CronStore {
        fn parse_schedule(&self, input: &str, job: &Value) -> Result<Value, String> {
            super::parse_schedule(input, now_epoch(), job["timezone"].as_str())
        }

        fn apply_schedule_update(
            &self,
            job: &mut Value,
            changes: &Value,
            _label: &str,
        ) -> Result<(), String> {
            if let Some(input) = job["schedule"].as_str() {
                job["schedule"] = self.parse_schedule(input, job)?;
            }
            job["schedule_display"] = changes
                .get("schedule_display")
                .or_else(|| job["schedule"].get("display"))
                .unwrap_or(&job["schedule_display"])
                .clone();
            if job["state"] != "paused" {
                job["next_run_at"] = next(job, now_epoch())?;
            }
            Ok(())
        }
    }

    impl JobStore for CronStore {
        fn cron_dir(&self) -> &Path {
            &self.dir
        }

        fn lock_jobs(&self, _fire_fence: Option<&str>) -> Result<Box<dyn DropGuard + '_>, String> {
            // All writers share one lock, including fire claims and paused drafts.
            Ok(Box::new(self.lease()?))
        }

        fn load_jobs(&self) -> Result<Vec<Value>, String> {
            let _guard = self.lease()?;
            let (jobs, repair) = self.read()?;
            if repair {
                self.publish(&jobs, &BTreeSet::new())?;
            }
            Ok(jobs)
        }

        fn save_jobs(&self, jobs: &[Value]) -> Result<(), String> {
            self.publish(jobs, &BTreeSet::new())
        }

        fn create_job(&self, fields: &Value, receipt: &Value) -> Result<Value, String> {
            self.insert_job(fields, Some(receipt))
        }
    }

    fn valid_schedule(schedule: &Value) -> bool {
        match schedule["kind"].as_str() {
            Some("once") => true,
            Some("interval") => schedule["minutes"]
                .as_f64()
                .is_some_and(|m| m.is_finite() && m > 0.0),
            Some("cron") => schedule["expr"]
                .as_str()
                .and_then(super::CronFields::parse)
                .is_some(),
            _ => false,
        }
    }

    impl CronStore {
        /// Operator edits cannot overwrite scheduler receipts or live claim state.
        pub fn update_job(
            &self,
            reference: &str,
            updates: &Value,
        ) -> Result<Option<Value>, String> {
            use crate::cron::{
                job_definition::JOB_DEFINITION_FIELDS, jobs_invariants, jobs_normalize, jobs_time,
                jobs_tristate, lifecycle_guard, quota_hold, scheduler_script,
            };
            let fields = updates.as_object().ok_or("Expected cron update object")?;
            for key in fields.keys() {
                if !JOB_DEFINITION_FIELDS.contains(&key.as_str())
                    && !matches!(key.as_str(), "repeat" | "wrap_response" | "catch_up")
                {
                    return Err(format!("Cron job field cannot be updated: {key}"));
                }
            }
            self.change(reference, |job| {
                let original = job.clone();
                let old_kind = &original["schedule"]["kind"];
                let changes = |field: &str| fields.contains_key(field);
                let id = coerce_job_text(&job["id"], "");
                job.as_object_mut().unwrap().extend(fields.clone());
                if changes("timezone") {
                    job["timezone"] = json!(jobs_time::normalize_timezone(&job["timezone"])?);
                }
                if changes("schedule") {
                    reject_finished(&original)?;
                    if let Some(raw) = job["schedule"].as_str() {
                        job["schedule"] = self.parse_schedule(raw, job)?;
                    }
                    if !valid_schedule(&job["schedule"]) {
                        return Err("Invalid schedule".into());
                    }
                    if !changes("repeat") && old_kind != &job["schedule"]["kind"] {
                        if job["schedule"]["kind"] == "once" && job["repeat"]["times"].is_null() {
                            job["repeat"]["times"] = 1.into();
                        } else if old_kind == "once" && job["repeat"]["times"] == 1 {
                            job["repeat"]["times"] = Value::Null;
                        }
                    }
                    self.apply_schedule_update(job, updates, &id)?;
                    quota_hold::clear_state(job);
                } else if changes("timezone") && job["state"] != "paused" {
                    reject_finished(&original)?;
                    job["next_run_at"] = next(job, now_epoch())?;
                }
                if changes("schedule") || changes("timezone") {
                    job.as_object_mut().unwrap().remove("pending_slot");
                }
                if let Some(raw) = fields.get("repeat") {
                    let times = super::normalize_repeat_value(raw.get("times").unwrap_or(raw))?;
                    job["repeat"] = json!({"times":times,"completed":original["repeat"]["completed"].as_u64().unwrap_or(0)});
                }
                if changes("skills") || changes("skill") {
                    let skills = canonical_skills(&updates["skill"], &updates["skills"]);
                    job["skill"] = json!(skills.first());
                    job["skills"] = json!(skills);
                }
                if changes("enabled_toolsets") {
                    job["enabled_toolsets"] = json!(jobs_normalize::normalize_enabled_toolsets(&job["enabled_toolsets"])?);
                    jobs_normalize::drop_default_mark_on_tool_edit(&original, job);
                }
                if changes("workdir") {
                    job["workdir"] = json!(super::normalize_workdir(&job["workdir"])?);
                }
                if changes("reasoning_effort") {
                    job["reasoning_effort"] = json!(super::normalize_reasoning_effort(&job["reasoning_effort"])?);
                }
                if changes("grace_minutes") {
                    job["grace_minutes"] = json!(jobs_time::normalize_grace_minutes(&job["grace_minutes"])?);
                }
                if changes("jitter_seconds") {
                    job["jitter_seconds"] = json!(jobs_time::normalize_jitter_seconds(&job["jitter_seconds"])?);
                }
                if changes("catch_up") {
                    job["catch_up"] = json!(jobs_tristate::normalize_catch_up(&job["catch_up"])?);
                }
                if changes("wrap_response") {
                    job["wrap_response"] = json!(jobs_tristate::normalize_wrap_response(&job["wrap_response"])?);
                }
                jobs_invariants::validate_schedule_knobs(&job["schedule"], &job["timezone"], &job["grace_minutes"])?;
                jobs_time::prune_inherited_knobs(job);
                let opt = |k: &str| jobs_normalize::normalize_job_optional_text(&job[k], false);
                let script = opt("script");
                let monitor = opt("monitor_script");
                let url = opt("monitor_url");
                jobs_invariants::validate_job_mode_invariants(monitor.as_deref(), url.as_deref(),
                    truthy(&job["no_agent"]), script.as_deref(), &self.home.join("scripts"))?;
                let prompt = coerce_job_text(&job["prompt"], "");
                if prompt.trim().is_empty() && script.is_none() && canonical_skills(&job["skill"], &job["skills"]).is_empty() {
                    return Err(super::EMPTY_PAYLOAD_ERROR.into());
                }
                if changes("prompt") || changes("script") || changes("monitor_script") {
                    let path = script.as_deref().map(|s| scheduler_script::resolve_script_path(&self.home, s)).transpose()?;
                    lifecycle_guard::check_gateway_lifecycle(Some(&prompt), path.as_deref()).map_err(|e| e.0)?;
                    if let Some(name) = monitor {
                        let path = scheduler_script::resolve_script_path(&self.home, &name)?;
                        lifecycle_guard::check_gateway_lifecycle(None, Some(&path)).map_err(|e| e.0)?;
                    }
                }
                Ok(())
            })
        }
    }

    fn complete(job: &mut Value) {
        job["enabled"] = false.into();
        job["state"] = "completed".into();
        job["next_run_at"] = Value::Null;
    }

    fn advance_after_run(job: &mut Value, now: f64, retry: bool) {
        let once = job["schedule"]["kind"] == "once";
        if truthy(&job["repeat"]) {
            let times = job["repeat"]["times"].as_u64().unwrap_or(0);
            let mut completed = job["repeat"]["completed"].as_u64().unwrap_or(0);
            if !(retry || once && times > 0 && completed > 0) {
                completed = completed.saturating_add(1);
                job["repeat"]["completed"] = completed.into();
            }
            if times > 0 && completed >= times {
                complete(job);
                return;
            }
        }
        if once {
            complete(job);
            return;
        }
        let future = super::compute_next_run(&job["schedule"], now, job["timezone"].as_str());
        job["next_run_at"] = json!(future);
        if future.is_some() {
            if job["state"] != "paused" {
                job["state"] = "scheduled".into();
            }
        } else if is_recurring(job) {
            job["state"] = "error".into();
            if !truthy(&job["last_error"]) {
                job["last_error"] = "Failed to compute next run for recurring schedule".into();
            }
        } else {
            complete(job);
        }
    }

    fn record_outcome(
        job: &mut Value,
        success: bool,
        message: Option<&str>,
        fields: &Value,
        now: &str,
    ) {
        use crate::cron::jobs_error_text::sanitize_persisted_error;
        let delivery = fields["delivery_error"]
            .as_str()
            .filter(|s| !s.trim().is_empty());
        let status = fields["status"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or(if !success {
                "error"
            } else if delivery.is_some() {
                "delivery_failed"
            } else {
                "ok"
            });
        let silent = truthy(&fields["silent"]);
        job["last_run_at"] = now.into();
        job["last_run_silent"] = silent.into();
        job["last_status"] = status.into();
        job["last_error"] = Value::Null;
        if success {
            job["failure_streak"] = 0.into();
            job.as_object_mut().unwrap().remove("preflight_alerted");
            job.as_object_mut().unwrap().remove("last_fire_error");
        } else if status != "cancelled" {
            let detail = message
                .filter(|s| !s.is_empty())
                .map(sanitize_persisted_error);
            job["last_error"] = json!(detail);
            job["failure_streak"] = job["failure_streak"]
                .as_u64()
                .unwrap_or(0)
                .saturating_add(1)
                .into();
            job["last_failure"] = json!({"at":now,"detail":detail.as_deref().unwrap_or(status)});
        }
        if delivery.is_some() || !(silent || status == "delivery_queued") {
            job["last_delivery_error"] = json!(delivery.map(sanitize_persisted_error));
        }
        job["fire_claim"] = Value::Null;
        if job.get("run_claim").is_some() {
            job["run_claim"] = Value::Null;
        }
        for key in [
            "manual_run_at",
            extra_fire::RESTORE_KEY,
            "manual_run_prompt",
            "pending_slot",
        ] {
            job.as_object_mut().unwrap().remove(key);
        }
    }

    impl CronStore {
        /// A web read must not repair jobs.json or initialize a ledger.
        pub(crate) fn snapshot(&self) -> Result<Vec<Value>, String> {
            Ok(self
                .read()?
                .0
                .into_iter()
                .map(normalize_job_record)
                .collect())
        }
        pub(crate) fn output_files(&self, id: &str) -> Vec<PathBuf> {
            if matches!(id.trim(), "" | "." | ".." | "unknown")
                || id.contains(['/', '\\', ':', '\0'])
            {
                return vec![];
            }
            let base = self.dir.join("output");
            let folder = base.join(id);
            if [&self.dir, &base, &folder]
                .iter()
                .any(|p| !p.symlink_metadata().is_ok_and(|m| m.is_dir()))
            {
                return vec![];
            }
            let Ok(entries) = fs::read_dir(folder) else {
                return vec![];
            };
            entries
                .flatten()
                .filter(|e| e.file_type().is_ok_and(|k| k.is_file()))
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|ext| ext == "md"))
                .collect()
        }

        pub fn save_job_output(&self, id: &str, output: &str, keep: usize) -> io::Result<PathBuf> {
            if matches!(id.trim(), "" | "." | "..") || id.contains(['/', '\\', ':', '\0']) {
                return Err(io::ErrorKind::InvalidInput.into());
            }
            let guard = self.lease().map_err(io::Error::other)?;
            let base = self.dir.join("output");
            let dir = base.join(id);
            for path in [&base, &dir] {
                if path.is_symlink() {
                    return Err(io::ErrorKind::PermissionDenied.into());
                }
                let mut builder = fs::DirBuilder::new();
                builder.recursive(true);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::DirBuilderExt;
                    builder.mode(0o700);
                }
                builder.create(path)?;
            }
            let stamp = utc_iso(now_epoch());
            let file = dir.join(format!(
                "{}.md",
                stamp[..19].replace('T', "_").replace(':', "-")
            ));
            let nonce: String = guard
                .0
                .query_row("SELECT lower(hex(randomblob(16)))", [], |row| row.get(0))
                .map_err(io::Error::other)?;
            let tmp = dir.join(format!(".output_{nonce}.tmp"));
            let mut f = private_file(&tmp)?;
            let result = (|| -> io::Result<()> {
                f.write_all(output.as_bytes())?;
                f.sync_all()?;
                drop(f);
                fs::rename(&tmp, &file)?;
                #[cfg(unix)]
                File::open(&dir)?.sync_all()?;
                Ok(())
            })();
            if let Err(e) = result {
                let _ = fs::remove_file(&tmp);
                return Err(e);
            }
            if keep > 0 {
                if let Ok(entries) = dir.read_dir() {
                    let mut files: Vec<_> = entries
                        .flatten()
                        .filter(|e| e.file_type().is_ok_and(|ty| ty.is_file()))
                        .map(|e| e.path())
                        .filter(|p| p.extension().is_some_and(|ext| ext == "md"))
                        .collect();
                    files.sort_unstable();
                    for stale in files.iter().rev().skip(keep) {
                        let _ = fs::remove_file(stale);
                    }
                }
            }
            Ok(file)
        }

        pub fn claim_dispatch(&self, id: &str) -> Result<bool, String> {
            let _guard = self.lease()?;
            let mut jobs = self.load_jobs()?;
            let Some(i) = jobs.iter().position(|j| j["id"] == id) else {
                return Ok(false);
            };
            let job = &mut jobs[i];
            let times = job["repeat"]["times"].as_u64().unwrap_or_default();
            if job["schedule"]["kind"] != "once" || times == 0 || extra_fire::is_extra(job) {
                return Ok(true);
            }
            let completed = job["repeat"]["completed"].as_u64().unwrap_or_default();
            if completed >= times {
                if job["last_run_at"].is_null() {
                    let removed = jobs.remove(i);
                    self.publish(&jobs, &BTreeSet::from([id.into()]))?;
                    crate::cron::jobs_oneshot_diagnostics::write_wedged(
                        &removed,
                        &utc_iso(now_epoch()),
                        |id, text| self.save_job_output(id, text, 50).map(|_| ()),
                    );
                } else {
                    complete(job);
                    self.save_jobs(&jobs)?;
                }
                return Ok(false);
            }
            job["repeat"]["completed"] = (completed + 1).into();
            self.save_jobs(&jobs)?;
            Ok(true)
        }

        pub fn mark_job_run(
            &self,
            id: &str,
            success: bool,
            message: Option<&str>,
            fields: &Value,
            config: &Value,
        ) -> Result<bool, String> {
            use crate::cron::{
                jobs_error_text, quota_hold, scheduler_authority, unreachable_retry,
            };
            let _guard = self.lease()?;
            let mut jobs = self.load_jobs()?;
            let Some(job) = jobs.iter_mut().find(|j| j["id"] == id) else {
                return Ok(false);
            };
            let execution_id = fields["execution_id"].as_str();
            let mut ids: Vec<_> = job["canonical_completions"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect();
            if execution_id.is_some_and(|key| ids.iter().any(|s| s == key)) {
                return Ok(true);
            }
            if fields["expected_fire_owner"]
                .as_str()
                .is_some_and(|owner| job["fire_claim"]["by"] != owner)
            {
                return Ok(false);
            }
            let now = now_epoch();
            let stamp = utc_iso(now);
            let extra = extra_fire::is_extra(job);
            let held = extra.then(|| extra_fire::held_markers(job));
            if fields["clear_delivery_queue"] == true {
                job["last_delivery_queued"] = Value::Null;
            }
            record_outcome(job, success, message, fields, &stamp);
            if let Some(Value::Object(markers)) = held {
                job.as_object_mut().unwrap().extend(markers);
            }
            if let Some(key) = execution_id {
                ids = scheduler_authority::replayable_completions(&self.home, id, &ids);
                ids.push(key.into());
                job["canonical_completions"] = json!(ids);
            }
            if extra {
                extra_fire::settle(job, &stamp, |schedule, _, zone| {
                    super::compute_next_run(schedule, now, zone.as_str())
                })?;
            } else {
                advance_after_run(job, now, truthy(&fields["ladder_rung"]));
            }
            let busy = truthy(&fields["storage_busy"]);
            if !success && !is_terminal_job(job) && (busy || truthy(&fields["model_unreachable"])) {
                let cause = if busy {
                    "storage_busy"
                } else {
                    "model_unreachable"
                };
                unreachable_retry::plan_retry(
                    job,
                    cause,
                    now,
                    unreachable_retry::retry_enabled(config),
                );
            } else {
                unreachable_retry::clear_state(job);
            }
            if let Some(seconds) = fields["quota_hold_seconds"]
                .as_f64()
                .filter(|s| s.is_finite() && *s > 0. && !success && !is_terminal_job(job))
            {
                let cadence = job["next_run_at"]
                    .as_str()
                    .and_then(parse_aware)
                    .and_then(|first| {
                        let second = super::compute_next_run(
                            &job["schedule"],
                            first,
                            job["timezone"].as_str(),
                        )?;
                        Some(parse_aware(&second)? - first)
                    });
                quota_hold::plan_hold(
                    job,
                    now,
                    seconds,
                    truthy(&fields["recover_consumed_fire"]),
                    cadence,
                    |schedule, after, zone| {
                        super::compute_next_run(schedule, parse_aware(after)?, zone)
                    },
                );
            } else {
                quota_hold::clear_state(job);
            }
            for row in &mut jobs {
                jobs_error_text::scrub_retained_stamps(row);
            }
            self.save_jobs(&jobs)?;
            Ok(true)
        }
    }

    mod due_scan {
        use super::super::{
            compute_next_run, has_pause_marker, is_terminal_job, truthy, CronFields,
        };
        use super::{
            claim_is_live, claim_owner_is_dead, error, machine_id, normalize_job_record, CronStore,
        };
        use crate::cron::{
            constants::{is_recurring, CLAIM_TTL_INACTIVITY_HEADROOM, FIRE_CLAIM_TTL_SECONDS},
            dispatch_hold,
            executions::Ledger,
            extra_fire, jobs_oneshot_diagnostics,
            jobs_time::{
                now_epoch, oneshot_instant, parse_aware, parse_iso, schedule_wall, utc_iso,
                zone_for_job,
            },
            missed_runs::{self, Action, MissedPlan, ONESHOT_GRACE_SECONDS},
            occurrences, quota_hold,
            store_health::StoreHealth,
            unreachable_retry,
        };
        use rusqlite::{Connection, OpenFlags};
        use serde_json::{json, Value};
        use std::{collections::BTreeSet, env};

        pub(super) fn run_ttl() -> f64 {
            let timeout = env::var("AMATERAS_CRON_TIMEOUT")
                .ok()
                .and_then(|v| v.trim().parse::<f64>().ok())
                .filter(|n| n.is_finite())
                .unwrap_or(600.);
            (timeout * CLAIM_TTL_INACTIVITY_HEADROOM as f64).max(1800.)
        }

        fn recoverable(job: &Value) -> bool {
            job["state"] == "error" && is_recurring(job)
        }

        fn cadence(job: &Value, now: f64, tz: Option<&str>) -> Option<f64> {
            let schedule = &job["schedule"];
            let gap = match schedule["kind"].as_str()? {
                "interval" => schedule["minutes"].as_f64()? * 60.,
                "cron" => {
                    let first = parse_aware(&compute_next_run(schedule, now, tz)?)?;
                    parse_aware(&compute_next_run(schedule, first, tz)?)? - first
                }
                _ => return None,
            };
            (gap > 0.).then_some(gap)
        }

        fn raw_wall(when: &str) -> Option<f64> {
            let split = when.find(['T', 't', ' '])? + 1;
            let clock = when[split..].split(['-', '+', 'Z']).next()?;
            parse_iso(&format!("{}{clock}Z", &when[..split]))
        }
        fn moved_off_schedule(job: &Value, slot: &str, at: f64, tz: Option<&str>) -> bool {
            if quota_hold::is_recovery_fire(job, slot)
                || unreachable_retry::is_retry_fire(job, slot)
            {
                return false;
            }
            let Some(expr) = job["schedule"]["expr"].as_str().and_then(CronFields::parse) else {
                return false;
            };
            let matches = |t: f64| expr.next_wall(t.floor() - 1.) == Some(t.floor());
            !schedule_wall(at, tz).is_none_or(matches) && !raw_wall(slot).is_some_and(matches)
        }

        struct Scan<'a> {
            store: &'a CronStore,
            now: f64,
            stamp: String,
            owner: String,
            ttl: f64,
            db: Option<Connection>,
            health: Option<&'a StoreHealth>,
            catch_up: bool,
            plans: Vec<(Value, MissedPlan)>,
            wedged: Vec<Value>,
            due: Vec<Value>,
        }
        impl Scan<'_> {
            fn stale(&self, job: &Value, gap: Option<f64>, running: bool) -> bool {
                if running
                    || job["last_status"] != "error"
                    || quota_hold::hold_active(job, self.now)
                    || claim_is_live(&job["fire_claim"], self.now, FIRE_CLAIM_TTL_SECONDS as f64)
                {
                    return false;
                }
                let Some(last) = job["last_run_at"].as_str().and_then(parse_aware) else {
                    return false;
                };
                let start = job["skip_missed_resumed_at"]
                    .as_str()
                    .and_then(parse_aware)
                    .map_or(last, |t| t.max(last));
                let grace = (gap.unwrap_or(0.) * 0.5).floor().clamp(120., 7200.);
                self.now - start > gap.unwrap_or(grace) + grace
            }

            // Return true only for intentional removal. Runtime annotations
            // are attached to the dispatched copy, never the stored record.
            fn evaluate(&mut self, job: &mut Value, running: bool) -> bool {
                let now = self.now;
                if !super::valid_schedule(&job["schedule"]) {
                    return false;
                }
                let once = job["schedule"]["kind"] == "once";
                let recurring = is_recurring(job);
                let cron = job["schedule"]["kind"] == "cron";
                if (is_terminal_job(job) && !recoverable(job))
                    || !job.get("enabled").is_none_or(truthy)
                {
                    return false;
                }
                if has_pause_marker(job) {
                    job["enabled"] = false.into();
                    job["state"] = "paused".into();
                    if !truthy(&job["paused_at"]) {
                        job["paused_at"] = json!(self.stamp);
                    }
                    if !truthy(&job["paused_reason"]) {
                        job["paused_reason"] = "auto-disabled: enabled+paused contradiction".into();
                    }
                    return false;
                }
                if once && claim_is_live(&job["run_claim"], now, self.ttl) {
                    return false;
                }
                let zone = zone_for_job(job);
                let tz = zone.as_deref();
                let schedule = job["schedule"].clone();
                let next = || compute_next_run(&schedule, now, tz);
                if let Some(slot) = occurrences::unclaimed_pending_slot(
                    job,
                    now,
                    &self.owner,
                    running,
                    claim_owner_is_dead(&job["pending_slot"]),
                )
                .map(str::to_owned)
                {
                    job["next_run_at"] = slot.into();
                    job.as_object_mut().unwrap().remove("pending_slot");
                }
                if !truthy(&job["next_run_at"]) {
                    if once && truthy(&job["last_run_at"]) {
                        return false;
                    }
                    let Some(recovered) = next() else {
                        return false;
                    };
                    job["next_run_at"] = recovered.into();
                    if recoverable(job) {
                        job["state"] = "scheduled".into();
                    }
                }
                let Some(mut slot) = job["next_run_at"].as_str().map(str::to_owned) else {
                    return false;
                };
                let Some(mut at) = oneshot_instant(&slot, tz) else {
                    return false;
                };
                let manual = job["manual_run_at"] == slot.as_str();
                if !manual
                    && self
                        .db
                        .as_ref()
                        .is_some_and(|db| occurrences::completed_occurrence(db, job, &slot))
                {
                    if recurring {
                        if let Some(s) = next() {
                            job["next_run_at"] = s.into();
                        }
                    }
                    return false;
                }
                if cron && !manual && tz.is_none() && at <= now && parse_iso(&slot).is_some() {
                    if let (Some(wall), Some(current)) = (raw_wall(&slot), schedule_wall(now, None))
                    {
                        if wall > current {
                            if let Some(s) = next() {
                                job["next_run_at"] = s.into();
                                return false;
                            }
                        }
                    }
                }
                if at > now && job["last_status"] != "error" {
                    return false;
                }
                let gap = cadence(job, now, tz);
                if recurring && at > now && self.stale(job, gap, running) {
                    let replacement = if cron {
                        next()
                    } else {
                        Some(self.stamp.clone())
                    };
                    if let Some(s) = replacement {
                        if let Some(earlier) = parse_aware(&s).filter(|&t| t < at) {
                            slot = s;
                            at = earlier;
                            job["next_run_at"] = json!(slot);
                        }
                    }
                }
                if at > now {
                    return false;
                }
                let mut dispatch = normalize_job_record(job.clone());
                if occurrences::spread_holds(&mut dispatch, at, now, &self.store.dir, gap) {
                    return false;
                }
                dispatch["_scheduled_instant"] = if manual {
                    Value::Null
                } else {
                    json!(occurrences::scheduled_instant(&slot))
                };
                if !manual && cron && moved_off_schedule(job, &slot, at, tz) {
                    if let Some(s) = next() {
                        job["next_run_at"] = s.into();
                    }
                    return false;
                }
                let spread = dispatch["_spread_seconds"].as_i64().unwrap_or_default();
                let grace = occurrences::spread_grace_seconds(job, gap).max(spread + 60);
                if !manual && recurring {
                    if let Some(plan) = missed_runs::fast_forward_missed_recurring(
                        job,
                        now,
                        grace,
                        self.catch_up,
                        next,
                        |prev| compute_next_run(&schedule, oneshot_instant(prev, tz)?, tz),
                    ) {
                        let skip = plan.skip_dispatch();
                        self.plans.push((job.clone(), plan.clone()));
                        if let Some(s) = plan.next_run_at {
                            job["next_run_at"] = s.into();
                        }
                        if skip {
                            return false;
                        }
                    }
                    let late = (now - at).max(0.);
                    let adjusted = late - spread as f64;
                    let kind = if adjusted > grace as f64 {
                        "catch_up"
                    } else if adjusted > 300. {
                        "late"
                    } else {
                        "on_time"
                    };
                    let stamp = json!({"scheduled_at":slot,"dispatched_at":self.stamp,
                        "lateness_seconds":(late*10.).round()/10.,"kind":kind});
                    dispatch["last_dispatch"] = stamp.clone();
                    job["last_dispatch"] = stamp;
                    job["pending_slot"] = occurrences::pending_slot_stamp(&slot, now, &self.owner);
                }
                if once {
                    let limit = ONESHOT_GRACE_SECONDS as f64;
                    let hold = dispatch_hold::grace_starts_at(&self.store.dir, at, limit);
                    let outage = self
                        .health
                        .is_some_and(|h| h.outage_covers(&self.store.dir, at, limit));
                    if let Some(plan) =
                        missed_runs::retire_expired_oneshot(job, now, Some(hold), outage)
                    {
                        if plan.action == Action::Retire {
                            self.plans.push((job.clone(), plan));
                            return true;
                        }
                        return false;
                    }
                    let times = job["repeat"]["times"].as_u64().unwrap_or_default();
                    if times > 0 && job["repeat"]["completed"].as_u64().unwrap_or_default() >= times
                    {
                        if running {
                            return false;
                        }
                        self.wedged.push(job.clone());
                        return true;
                    }
                    let mut claim = json!({"at":self.stamp,"by":self.owner});
                    if now - at > limit {
                        claim["outage"] = true.into();
                    }
                    job["run_claim"] = claim.clone();
                    dispatch["run_claim"] = claim;
                }
                self.due.push(dispatch);
                false
            }
        }

        impl CronStore {
            pub fn get_due_jobs(&self) -> Result<Vec<Value>, String> {
                self.get_due_jobs_with_config(&Value::Null, None)
            }
            pub fn get_due_jobs_with_config(
                &self,
                config: &Value,
                health: Option<&StoreHealth>,
            ) -> Result<Vec<Value>, String> {
                self.get_due_jobs_matching(config, health, |_| true)
            }
            pub(crate) fn get_due_jobs_matching(
                &self,
                config: &Value,
                health: Option<&StoreHealth>,
                selected: impl Fn(&Value) -> bool,
            ) -> Result<Vec<Value>, String> {
                let guard = self.lease()?;
                let (mut jobs, repair) = self.read()?;
                let original = jobs.clone();
                let now = now_epoch();
                let days = config["completed_retention_days"].as_f64().unwrap_or(7.);
                for job in &mut jobs {
                    if !selected(job) {
                        continue;
                    }
                    if !truthy(&job["id"]) {
                        let legacy = job.as_object_mut().unwrap().remove("job_id").filter(truthy);
                        job["id"] = if let Some(id) = legacy {
                            id
                        } else {
                            let id: String = guard
                                .0
                                .query_row("SELECT lower(hex(randomblob(6)))", [], |r| r.get(0))
                                .map_err(error)?;
                            id.into()
                        };
                    }
                    if !job["schedule"].is_object() {
                        job["schedule"] = json!({});
                    }
                    for key in ["next_run_at", "last_run_at"] {
                        if !job[key].is_null() && job[key].as_str().and_then(parse_aware).is_none()
                        {
                            job.as_object_mut().unwrap().remove(key);
                        }
                    }
                }
                let path = self.dir.join("executions.db");
                let mut ledger = None;
                let mut running = BTreeSet::new();
                let mut db = None;
                if path.is_file() {
                    let l = Ledger::open(&self.home)?;
                    let ids: Vec<_> = jobs.iter().filter_map(|j| j["id"].as_str()).collect();
                    for batch in ids.chunks(500) {
                        running.extend(l.live_executions(batch).map_err(error)?.into_keys());
                    }
                    db = Some(
                        Connection::open_with_flags(
                            crate::amateras_constants::resolve_parent(&path)?,
                            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
                        )
                        .map_err(error)?,
                    );
                    ledger = Some(l);
                }
                let mut scan = Scan {
                    store: self,
                    now,
                    stamp: utc_iso(now),
                    owner: machine_id(),
                    ttl: run_ttl(),
                    db,
                    health,
                    catch_up: config["catch_up"].as_bool().unwrap_or(true),
                    plans: Vec::new(),
                    wedged: Vec::new(),
                    due: Vec::new(),
                };
                let mut removed = BTreeSet::new();
                jobs.retain_mut(|job| {
                    if !selected(job) {
                        return true;
                    }
                    let expired = days > 0.0
                        && job["state"] == "completed"
                        && job["schedule"]["kind"] == "once"
                        && job["last_run_at"]
                            .as_str()
                            .and_then(parse_aware)
                            .is_some_and(|t| t < now - days * 86400.);
                    let active = job["id"].as_str().is_some_and(|id| running.contains(id));
                    if expired || scan.evaluate(job, active) {
                        if let Some(id) = job["id"].as_str() {
                            removed.insert(id.to_owned());
                        }
                        false
                    } else {
                        true
                    }
                });
                if repair || jobs != original {
                    // Never expose an unpersisted one-shot claim to the caller.
                    self.publish(&jobs, &removed)?;
                }
                if let Some(h) = health {
                    h.end_recovery_window(&self.dir);
                }
                let save = |id: &str, text: &str| self.save_job_output(id, text, 50).map(|_| ());
                for job in scan.wedged {
                    jobs_oneshot_diagnostics::write_wedged(&job, &scan.stamp, save);
                }
                if !scan.plans.is_empty() && ledger.is_none() {
                    match Ledger::open(&self.home) {
                        Ok(l) => ledger = Some(l),
                        Err(e) => eprintln!("Cannot record missed cron slots: {e}"),
                    }
                }
                for (job, plan) in scan.plans {
                    if plan.action == Action::Retire {
                        jobs_oneshot_diagnostics::write_missed(
                            &job,
                            &plan.first,
                            &scan.stamp,
                            save,
                        );
                    }
                    if let Some(l) = ledger.as_mut() {
                        plan.on_saved(&job, &self.dir, l, |_| {});
                    }
                }
                Ok(scan.due)
            }

            pub fn advance_next_runs(&self, ids: &[&str]) -> Result<(), String> {
                if ids.is_empty() {
                    return Ok(());
                }
                let wanted: BTreeSet<_> = ids.iter().copied().collect();
                let _guard = self.lease()?;
                let (mut jobs, mut changed) = self.read()?;
                let now = now_epoch();
                for job in &mut jobs {
                    if !job["id"].as_str().is_some_and(|id| wanted.contains(id))
                        || (is_terminal_job(job) && !recoverable(job))
                        || !is_recurring(job)
                        || extra_fire::queued(job)
                    {
                        continue;
                    }
                    if let Some(next) =
                        compute_next_run(&job["schedule"], now, zone_for_job(job).as_deref())
                    {
                        if job["next_run_at"] != next.as_str() {
                            job["next_run_at"] = next.into();
                            changed = true;
                        }
                    }
                }
                if changed {
                    self.publish(&jobs, &BTreeSet::new())?;
                }
                Ok(())
            }
        }

        #[cfg(test)]
        mod tests {
            use super::*;
            use std::{
                fs,
                hash::{BuildHasher, RandomState},
            };
            struct Fixture(CronStore);
            impl Fixture {
                fn new(jobs: Value) -> Self {
                    let home = env::temp_dir()
                        .join(format!("aa-due-{:x}", RandomState::new().hash_one("due")));
                    fs::create_dir(&home).unwrap();
                    let store = CronStore::open(&home).unwrap();
                    store
                        .publish(jobs.as_array().unwrap(), &BTreeSet::new())
                        .unwrap();
                    Self(store)
                }
            }
            impl Drop for Fixture {
                fn drop(&mut self) {
                    let _ = fs::remove_dir_all(&self.0.home);
                }
            }

            #[test]
            fn one_shot_lock_and_record_repair() {
                let at = utc_iso(now_epoch() - 10.);
                let fixture = Fixture::new(json!([
                    {"job_id":"once","schedule":{"kind":"once","run_at":at},"next_run_at":"bad"},
                    {"id":"paused","enabled":true,"state":"paused","schedule":{"kind":"interval","minutes":1},"next_run_at":at},
                    {"id":"disabled","enabled":false,"next_run_at":at},
                    {"id":"old","state":"completed","schedule":{"kind":"once"},"last_run_at":utc_iso(now_epoch()-864000.)}
                ]));
                let store = &fixture.0;
                let due = store.get_due_jobs().unwrap();
                assert_eq!(due.len(), 1);
                assert_eq!(due[0]["id"], "once");
                assert!(due[0]["run_claim"]["by"].is_string());
                assert!(store.get_due_jobs().unwrap().is_empty());
                assert_eq!(store.get_job("paused").unwrap().unwrap()["enabled"], false);
                assert!(store.get_job("old").unwrap().is_none());
            }

            #[test]
            fn batch_advance_and_pending_slot_recovery() {
                let at = utc_iso(now_epoch() - 10.);
                let fixture = Fixture::new(json!([
                    {"id":"r","schedule":{"kind":"interval","minutes":30},"next_run_at":at},
                    {"id":"done","state":"completed","schedule":{"kind":"interval","minutes":30},"next_run_at":at},
                    {"id":"future","schedule":{"kind":"once","run_at":utc_iso(now_epoch()+3600.)}}
                ]));
                let store = &fixture.0;
                let due = store.get_due_jobs().unwrap();
                assert_eq!(due.len(), 1);
                assert_eq!(due[0]["last_dispatch"]["kind"], "on_time");
                store
                    .advance_next_runs(&["r", "r", "done", "missing", "future"])
                    .unwrap();
                let saved = store.get_job("r").unwrap().unwrap();
                assert_ne!(saved["next_run_at"], at);
                assert_eq!(saved["pending_slot"]["scheduled_at"], at);
                assert!(saved.get("_scheduled_instant").is_none());
                assert_eq!(store.get_job("done").unwrap().unwrap()["next_run_at"], at);
                assert_eq!(store.get_due_jobs().unwrap()[0]["next_run_at"], at);
            }

            #[test]
            fn missed_runs_skip_or_collapse_and_expired_once_retires() {
                let at = utc_iso(now_epoch() - 3600.);
                let fixture = Fixture::new(json!([
                    {"id":"yes","schedule":{"kind":"interval","minutes":5},"catch_up":true,"next_run_at":at},
                    {"id":"no","schedule":{"kind":"interval","minutes":5},"catch_up":false,"next_run_at":at},
                    {"id":"expired","schedule":{"kind":"once","run_at":at},"next_run_at":at}
                ]));
                let store = &fixture.0;
                let due = store.get_due_jobs().unwrap();
                assert_eq!(due.len(), 1);
                assert_eq!(due[0]["id"], "yes");
                assert_eq!(due[0]["last_dispatch"]["kind"], "catch_up");
                assert!(store.get_job("expired").unwrap().is_none());
                assert_ne!(store.get_job("no").unwrap().unwrap()["next_run_at"], at);
            }
        }
    }

    fn claim_hostname() -> Option<String> {
        fs::read_to_string("/proc/sys/kernel/hostname")
            .ok()
            .or_else(|| std::env::var("COMPUTERNAME").ok())
            .or_else(|| std::env::var("HOSTNAME").ok())
            .map(|name| name.trim().to_owned())
            .filter(|name| !name.is_empty())
    }

    pub fn machine_id() -> String {
        std::env::var("AMATERAS_MACHINE_ID")
            .ok()
            .map(|id| id.trim().to_owned())
            .filter(|id| !id.is_empty())
            .unwrap_or_else(|| {
                format!(
                    "{}:{}",
                    claim_hostname().as_deref().unwrap_or("unknown"),
                    std::process::id()
                )
            })
    }

    fn claim_owner_is_dead(claim: &Value) -> bool {
        let Some(host) = claim_hostname() else {
            return false;
        };
        crate::cron::scheduler_ownership::claim_owner_is_dead(claim, &host, |pid| {
            if pid == 0 || !cfg!(target_os = "linux") || !Path::new("/proc/self/stat").exists() {
                return None;
            }
            match crate::cron::executions::process_start(pid) {
                Ok(_) => Some(true),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Some(false),
                Err(_) => None,
            }
        })
    }

    pub fn claim_is_live(claim: &Value, now: f64, ttl_seconds: f64) -> bool {
        claim["at"]
            .as_str()
            .and_then(parse_aware)
            .is_some_and(|at| (0.0..ttl_seconds).contains(&(now - at)))
            && !claim_owner_is_dead(claim)
    }

    impl CronStore {
        /// Cancel the current execution without cancelling future occurrences.
        pub fn cancel_job_run(&self, id: &str, reason: Option<&str>) -> Result<Value, String> {
            let ledger = Ledger::open(&self.home)?;
            cancel_run(&self.home, &ledger, id, reason).map_err(error)
        }

        /// Roll back a failed handoff before the execution ledger has accepted it.
        /// Call under the same lease as acquisition when creating an execution.
        /// An intervening heartbeat, ownership change or dispatch consumes this receipt.
        pub fn release_unstarted_claim(&self, claimed: &Value) -> Result<bool, String> {
            let Some(id) = claimed["id"].as_str().filter(|v| !v.is_empty()) else {
                return Ok(false);
            };
            if truthy(&claimed["execution_id"]) || !claimed["_unstarted_undo"].is_object() {
                return Ok(false);
            }
            let _guard = self.lease()?;
            let mut jobs = self.load_jobs()?;
            let Some(job) = jobs.iter_mut().find(|job| job["id"] == id) else {
                return Ok(false);
            };
            if job["repeat"]["completed"] != claimed["repeat"]["completed"]
                || job["run_claim"] != claimed["run_claim"]
                || !extra_fire::release_unstarted_manual_claim(job, claimed)
            {
                return Ok(false);
            }
            if job["schedule"]["kind"] == "once" && job["run_claim"].is_object() {
                job["run_claim"] = if truthy(&job["run_claim"]["outage"]) {
                    json!({"outage":true})
                } else {
                    Value::Null
                };
            }
            self.save_jobs(&jobs)?;
            Ok(true)
        }

        /// A handoff failure precedes execution and has no execution status.
        pub fn note_fire_forward_failure(&self, id: &str, detail: &str) -> Result<bool, String> {
            let _guard = self.lease()?;
            let mut jobs = self.load_jobs()?;
            let Some(job) = jobs.iter_mut().find(|job| job["id"] == id) else {
                return Ok(false);
            };
            let detail: String = crate::cron::jobs_error_text::sanitize_persisted_error(detail)
                .chars()
                .take(500)
                .collect();
            job["last_fire_error"] = json!({"at":utc_iso(now_epoch()),"detail":detail});
            self.save_jobs(&jobs)?;
            Ok(true)
        }

        fn set_preflight_alert(&self, id: &str, value: bool) -> Result<bool, String> {
            let _guard = self.lease()?;
            let mut jobs = self.load_jobs()?;
            let Some(job) = jobs.iter_mut().find(|job| job["id"] == id) else {
                return Ok(false);
            };
            let prior = truthy(&job["preflight_alerted"]);
            if prior != value {
                if value {
                    job["preflight_alerted"] = true.into();
                } else {
                    job.as_object_mut().unwrap().remove("preflight_alerted");
                }
                self.save_jobs(&jobs)?;
            }
            Ok(prior)
        }

        /// Return whether the operator had already been alerted.
        pub fn mark_preflight_alerted(&self, id: &str) -> Result<bool, String> {
            self.set_preflight_alert(id, true)
        }

        pub fn clear_preflight_alerted(&self, id: &str) -> Result<(), String> {
            self.set_preflight_alert(id, false).map(|_| ())
        }

        /// Explicitly create a new one-shot occurrence, resetting its spent budget.
        pub fn rearm_oneshot(
            &self,
            reference: &str,
            run_at: &str,
        ) -> Result<Option<Value>, String> {
            use crate::cron::constants::FIRE_CLAIM_TTL_SECONDS;
            self.change(reference, |job| {
                let now = now_epoch();
                let zone = job["timezone"].as_str();
                let schedule = super::parse_schedule(run_at, now, zone)?;
                if job["schedule"]["kind"] != "once" || schedule["kind"] != "once" {
                    return Err(
                        "Only a one-shot job can be re-armed with a new one-shot time".into(),
                    );
                }
                let next = super::compute_next_run(&schedule, now, zone)
                    .ok_or("Cannot re-arm a one-shot outside its grace window")?;
                if claim_is_live(&job["run_claim"], now, due_scan::run_ttl())
                    || claim_is_live(&job["fire_claim"], now, FIRE_CLAIM_TTL_SECONDS as f64)
                {
                    return Err("Cannot re-arm a one-shot with a live claim".into());
                }
                if !job["repeat"].is_object() {
                    job["repeat"] = json!({"times":1});
                }
                job["repeat"]["completed"] = 0.into();
                job["schedule_display"] = schedule["display"].clone();
                job["schedule"] = schedule;
                job["run_claim"] = Value::Null;
                job["fire_claim"] = Value::Null;
                activate(job);
                job["next_run_at"] = next.into();
                Ok(())
            })
        }

        fn refresh_claim(&self, id: &str, key: &str, owner: &str) -> Result<bool, String> {
            let _guard = self.lease()?;
            let mut jobs = self.load_jobs()?;
            let Some(job) = jobs.iter_mut().find(|job| job["id"] == id) else {
                return Ok(false);
            };
            if (key == "run_claim" && job["schedule"]["kind"] != "once")
                || owner.trim().is_empty()
                || job[key]["by"] != owner
            {
                return Ok(false);
            }
            job[key]["at"] = json!(utc_iso(now_epoch()));
            self.save_jobs(&jobs)?;
            Ok(true)
        }

        pub fn heartbeat_fire_claim(&self, id: &str, expected_owner: &str) -> Result<bool, String> {
            self.refresh_claim(id, "fire_claim", expected_owner)
        }

        pub fn heartbeat_run_claim(&self, id: &str, expected_owner: &str) -> Result<bool, String> {
            self.refresh_claim(id, "run_claim", expected_owner)
        }

        pub fn clear_run_claim(&self, id: &str) -> Result<bool, String> {
            let _guard = self.lease()?;
            let mut jobs = self.load_jobs()?;
            let Some(job) = jobs.iter_mut().find(|job| job["id"] == id) else {
                return Ok(false);
            };
            let claim = &job["run_claim"];
            let outage = json!({"outage":true});
            if job["schedule"]["kind"] != "once" || claim.is_null() || claim == &outage {
                return Ok(false);
            }
            job["run_claim"] = if truthy(&claim["outage"]) {
                outage
            } else {
                Value::Null
            };
            self.save_jobs(&jobs)?;
            Ok(true)
        }

        /// The caller supplies a unique owner token for each acquisition.
        /// Re-read the job under the store lease before checking its current slot.
        pub fn claim_job_for_fire(
            &self,
            job: &Value,
            owner: &str,
        ) -> Result<Option<Value>, String> {
            self.claim_job_for_fire_with_options(
                job,
                owner,
                crate::cron::constants::FIRE_CLAIM_TTL_SECONDS as f64,
                false,
                false,
                job["_scheduled_instant"]
                    .as_str()
                    .or(job["next_run_at"].as_str()),
            )
        }

        pub fn claim_job_for_fire_with_options(
            &self,
            snapshot: &Value,
            owner: &str,
            ttl_seconds: f64,
            force: bool,
            manual: bool,
            occurrence: Option<&str>,
        ) -> Result<Option<Value>, String> {
            use crate::cron::{constants::FIRE_CLAIM_SKEW_SECONDS, occurrences};
            let Some(id) = snapshot["id"].as_str().filter(|id| !id.is_empty()) else {
                return Ok(None);
            };
            if owner.trim().is_empty() {
                return Err("Expected a unique cron fire owner".into());
            }
            let _guard = self.lease()?;
            let mut jobs = self.load_jobs()?;
            let Some(job) = jobs.iter_mut().find(|job| job["id"] == id) else {
                return Ok(None);
            };
            let recoverable = job["state"] == "error" && is_recurring(job);
            if (is_terminal_job(job) && !recoverable) || (!force && !super::is_job_runnable(job)) {
                return Ok(None);
            }
            let now = now_epoch();
            if claim_is_live(&job["fire_claim"], now, ttl_seconds) {
                return Ok(None);
            }
            let slot = snapshot["next_run_at"].as_str();
            let pending = job["pending_slot"]["scheduled_at"].as_str();
            if !force && !manual {
                let Some(at) = slot.and_then(parse_aware) else {
                    return Ok(None);
                };
                if at - now >= FIRE_CLAIM_SKEW_SECONDS as f64
                    || (slot != job["next_run_at"].as_str() && slot != pending)
                {
                    return Ok(None);
                }
            }
            let manual_fire =
                force || manual || (slot.is_some() && slot == job["manual_run_at"].as_str());
            let mut instant = None;
            if !manual_fire {
                instant = slot.and_then(occurrences::scheduled_instant);
                let path = self.dir.join("executions.db");
                if path.try_exists().map_err(error)? {
                    let db = Connection::open_with_flags(
                        crate::amateras_constants::resolve_parent(&path)?,
                        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
                    )
                    .map_err(error)?;
                    if occurrences::redelivered_occurrence_taken(
                        &db,
                        job,
                        occurrence.unwrap_or_default(),
                        instant.as_deref(),
                    )
                    .map_err(error)?
                    {
                        return Ok(None);
                    }
                    if instant
                        .as_deref()
                        .is_some_and(|s| occurrences::completed_occurrence(&db, job, s))
                    {
                        if is_recurring(job) {
                            if let Some(next) = super::compute_next_run(
                                &job["schedule"],
                                now,
                                job["timezone"].as_str(),
                            ) {
                                job["next_run_at"] = json!(next);
                                self.save_jobs(&jobs)?;
                            }
                        }
                        return Ok(None);
                    }
                }
            }
            if force {
                activate(job);
            }
            job["fire_claim"] = json!({"at":utc_iso(now), "by":owner});
            // Keep the slot receipt on the returned snapshot only until handoff succeeds.
            let undo =
                extra_fire::claim_slot(job, now, manual_fire, true, |schedule, _, timezone| {
                    super::compute_next_run(schedule, now, timezone.as_str())
                });
            let mut claimed = job.clone();
            self.save_jobs(&jobs)?;
            claimed["_scheduled_instant"] = json!(instant);
            if let Some(undo) = undo {
                claimed["_unstarted_undo"] = undo;
            }
            Ok(Some(claimed))
        }
    }

    #[cfg(test)]
    mod claim_tests {
        use super::*;

        fn isolated() -> CronStore {
            use std::hash::{BuildHasher, RandomState};
            let dir = std::env::temp_dir().join(format!(
                "amateras-claim-{:016x}",
                RandomState::new().hash_one("fire")
            ));
            fs::create_dir(&dir).unwrap();
            CronStore::open(&dir).unwrap()
        }

        #[test]
        fn failed_handoff_restores_the_original_slot_and_pending_marker_once() {
            let store = isolated();
            let at = utc_iso(now_epoch() - 30.);
            let job = json!({"id":"r","state":"scheduled","next_run_at":at,
                "pending_slot":{"scheduled_at":at,"by":"scheduler"},
                "schedule":{"kind":"interval","minutes":30}});
            store.save_jobs(std::slice::from_ref(&job)).unwrap();
            let claimed = store.claim_job_for_fire(&job, "worker").unwrap().unwrap();
            assert_ne!(claimed["next_run_at"], job["next_run_at"]);
            assert!(claimed.get("pending_slot").is_none());
            assert!(store.release_unstarted_claim(&claimed).unwrap());
            assert!(!store.release_unstarted_claim(&claimed).unwrap());
            let restored = store.load_jobs().unwrap().remove(0);
            assert_eq!(restored["next_run_at"], job["next_run_at"]);
            assert_eq!(restored["pending_slot"], job["pending_slot"]);
            assert!(restored["fire_claim"].is_null());
            assert!(restored.get("_unstarted_undo").is_none());
            fs::remove_dir_all(&store.home).unwrap();
        }

        #[test]
        fn manual_rollback_preserves_edits_and_refuses_started_or_replaced_claims() {
            let store = isolated();
            let job = json!({"id":"m","schedule":{"kind":"interval","minutes":5},
                "next_run_at":utc_iso(now_epoch()+3600.)});
            store.save_jobs(std::slice::from_ref(&job)).unwrap();
            let claimed = store
                .claim_job_for_fire_with_options(&job, "owner", 300., false, true, None)
                .unwrap()
                .unwrap();
            let mut started = claimed.clone();
            started["execution_id"] = "exec".into();
            assert!(!store.release_unstarted_claim(&started).unwrap());
            let mut stale = claimed.clone();
            stale["fire_claim"]["by"] = "previous".into();
            assert!(!store.release_unstarted_claim(&stale).unwrap());
            let mut jobs = store.load_jobs().unwrap();
            jobs[0]["schedule"]["minutes"] = 90.into();
            let edited = utc_iso(now_epoch() + 5400.);
            jobs[0]["next_run_at"] = json!(edited);
            store.save_jobs(&jobs).unwrap();
            assert!(store.release_unstarted_claim(&claimed).unwrap());
            let current = store.load_jobs().unwrap().remove(0);
            assert_eq!(current["next_run_at"], edited);
            assert!(current["fire_claim"].is_null());
            fs::remove_dir_all(&store.home).unwrap();
        }

        #[test]
        fn unstarted_once_preserves_outage_and_rearm_checks_live_claims() {
            let store = isolated();
            let at = utc_iso(now_epoch() - 10.);
            let job = json!({"id":"one","schedule":{"kind":"once","run_at":at},"next_run_at":at,
                "run_claim":{"at":utc_iso(now_epoch()),"by":"local","outage":true},
                "repeat":{"times":1,"completed":0}});
            store.save_jobs(std::slice::from_ref(&job)).unwrap();
            let claimed = store.claim_job_for_fire(&job, "current").unwrap().unwrap();
            assert!(store.rearm_oneshot("one", "in 1h").is_err());
            assert!(store.release_unstarted_claim(&claimed).unwrap());
            assert_eq!(
                store.load_jobs().unwrap()[0]["run_claim"],
                json!({"outage":true})
            );
            let claimed = store.claim_job_for_fire(&job, "new").unwrap().unwrap();
            assert!(store.claim_dispatch("one").unwrap());
            assert!(!store.release_unstarted_claim(&claimed).unwrap());
            assert!(store
                .mark_job_run(
                    "one",
                    true,
                    None,
                    &json!({"expected_fire_owner":"new"}),
                    &Value::Null
                )
                .unwrap());
            assert!(store.rearm_oneshot("one", "every 1h").is_err());
            let rearmed = store.rearm_oneshot("one", "in 1h").unwrap().unwrap();
            assert_eq!(rearmed["repeat"]["completed"], 0);
            assert_eq!(rearmed["state"], "scheduled");
            assert!(rearmed["fire_claim"].is_null());
            assert!(rearmed["run_claim"].is_null());
            fs::remove_dir_all(&store.home).unwrap();
        }

        #[test]
        fn failures_and_idle_cancellation_leave_the_schedule_intact() {
            let store = isolated();
            let job = json!({"id":"r","schedule":{"kind":"interval","minutes":5},
                "next_run_at":utc_iso(now_epoch()+300.)});
            store.save_jobs(std::slice::from_ref(&job)).unwrap();
            assert!(!store
                .note_fire_forward_failure("missing", "no route")
                .unwrap());
            assert!(store
                .note_fire_forward_failure("r", &"失敗".repeat(500))
                .unwrap());
            assert!(!store.mark_preflight_alerted("r").unwrap());
            assert!(store.mark_preflight_alerted("r").unwrap());
            store.clear_preflight_alerted("r").unwrap();
            assert_eq!(store.cancel_job_run("r", None).unwrap()["cancelled"], false);
            let row = store.load_jobs().unwrap().remove(0);
            assert_eq!(row["next_run_at"], job["next_run_at"]);
            assert!(
                row["last_fire_error"]["detail"]
                    .as_str()
                    .unwrap()
                    .chars()
                    .count()
                    <= 500
            );
            assert!(row.get("preflight_alerted").is_none());
            assert!(row.get("last_run_at").is_none());
            fs::remove_dir_all(&store.home).unwrap();
        }

        #[test]
        fn stale_or_missing_slot_cannot_consume_a_dispatch() {
            let store = isolated();
            let mut job = json!({"id":"j","schedule":{"kind":"once"}});
            assert!(!store.claim_dispatch("j").unwrap());
            store.save_jobs(std::slice::from_ref(&job)).unwrap();
            assert!(store.claim_job_for_fire(&job, "a").unwrap().is_none());
            job["next_run_at"] = json!(utc_iso(100.0));
            let stale = job.clone();
            job["next_run_at"] = json!(utc_iso(200.0));
            store.save_jobs(std::slice::from_ref(&job)).unwrap();
            assert!(store.claim_job_for_fire(&stale, "b").unwrap().is_none());
            job["pending_slot"] = json!({"scheduled_at":utc_iso(100.0)});
            store.save_jobs(std::slice::from_ref(&job)).unwrap();
            let claimed = store.claim_job_for_fire(&stale, "c").unwrap().unwrap();
            assert_eq!(claimed["_scheduled_instant"], utc_iso(100.0));
            fs::remove_dir_all(&store.home).unwrap();
        }

        #[test]
        fn malformed_recurrence_cannot_loop_or_panic() {
            assert!(parse_jobs_file(r#"[{"id":"j","repeat":5}]"#).is_err());
            assert!(!valid_schedule(&json!({"kind":"cron","expr":"?"})));
            for minutes in [-1, 0] {
                let schedule = json!({"kind":"interval","minutes":minutes});
                assert!(!valid_schedule(&schedule));
                assert!(super::super::compute_next_run(&schedule, 100.0, None).is_none());
            }
        }

        #[test]
        fn claim_expiry_excludes_future_and_exact_deadline() {
            let claim = json!({"at":utc_iso(100.0),"by":"opaque"});
            assert!(claim_is_live(&claim, 100.0, 300.0));
            assert!(!claim_is_live(&claim, 99.0, 300.0));
            assert!(!claim_is_live(&claim, 400.0, 300.0));
            assert!(!claim_is_live(&json!({"at":"invalid"}), 100.0, 300.0));
        }

        #[test]
        fn owner_checked_heartbeats_and_outage_marker() {
            let store = isolated();
            let job = json!({"id":"j","schedule":{"kind":"once"},"next_run_at":utc_iso(100.0),
                "run_claim":{"by":"scheduler","at":utc_iso(20.0),"outage":true}});
            store.save_jobs(std::slice::from_ref(&job)).unwrap();
            let acquired = store.claim_job_for_fire(&job, "worker1").unwrap().unwrap();
            assert_eq!(acquired["_scheduled_instant"], utc_iso(100.0));
            assert!(store.claim_job_for_fire(&job, "worker2").unwrap().is_none());
            assert!(!store.heartbeat_fire_claim("j", "worker2").unwrap());
            assert!(store.heartbeat_fire_claim("j", "worker1").unwrap());
            assert!(!store.heartbeat_run_claim("j", "worker1").unwrap());
            assert!(store.heartbeat_run_claim("j", "scheduler").unwrap());
            assert!(store.clear_run_claim("j").unwrap());
            assert!(!store.clear_run_claim("j").unwrap());
            let stored = store.get_job("j").unwrap().unwrap();
            assert_eq!(stored["run_claim"], json!({"outage":true}));
            assert!(stored.get("_scheduled_instant").is_none());
            fs::remove_dir_all(&store.home).unwrap();
        }

        #[test]
        fn completed_and_redelivered_slots_are_suppressed_but_manual_runs_are_allowed() {
            let store = isolated();
            let slot = utc_iso(100.0);
            let mut job = json!({"id":"j","schedule":{"kind":"once"},"next_run_at":slot});
            store.save_jobs(std::slice::from_ref(&job)).unwrap();
            let db = Connection::open(store.dir.join("executions.db")).unwrap();
            db.execute_batch(
                "CREATE TABLE executions(id TEXT,job_id TEXT,scheduled_instant TEXT,
                status TEXT,finished_at TEXT,claimed_at TEXT)",
            )
            .unwrap();
            db.execute(
                "INSERT INTO executions VALUES('e','j',?1,'completed',?1,NULL)",
                [&slot],
            )
            .unwrap();
            assert!(store.claim_job_for_fire(&job, "a").unwrap().is_none());
            let old = job.clone();
            job["next_run_at"] = json!(utc_iso(200.0));
            store.save_jobs(std::slice::from_ref(&job)).unwrap();
            assert!(store.claim_job_for_fire(&old, "b").unwrap().is_none());
            let claimed = store
                .claim_job_for_fire_with_options(&job, "c", 300.0, false, true, None)
                .unwrap()
                .unwrap();
            assert!(claimed["_scheduled_instant"].is_null());
            assert_eq!(
                claimed["_unstarted_undo"]["next_run_at"],
                job["next_run_at"]
            );
            assert!(store
                .get_job("j")
                .unwrap()
                .unwrap()
                .get("_unstarted_undo")
                .is_none());
            drop(db);
            fs::remove_dir_all(&store.home).unwrap();
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        struct Home(PathBuf);
        impl Home {
            fn new() -> Self {
                use std::hash::{BuildHasher, RandomState};
                let dir = std::env::temp_dir()
                    .join(format!("cron-store-{:x}", RandomState::new().hash_one(1)));
                fs::create_dir(&dir).unwrap();
                Self(dir)
            }
        }
        impl Drop for Home {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }

        #[test]
        fn completion_requires_current_owner_and_does_not_double_count() {
            let home = Home::new();
            let store = CronStore::open(&home.0).unwrap();
            let mut row = store
                .create_job(&json!({"prompt":"run","schedule":"in 1h"}))
                .unwrap();
            let id = row["id"].as_str().unwrap().to_owned();
            row["fire_claim"] = json!({"by":"owner"});
            store.save_jobs(&[row]).unwrap();
            assert!(store.claim_dispatch(&id).unwrap());
            let mut meta = json!({"expected_fire_owner":"old","execution_id":"run-1"});
            assert!(!store
                .mark_job_run(&id, true, None, &meta, &Value::Null)
                .unwrap());
            meta["expected_fire_owner"] = "owner".into();
            for _ in 0..2 {
                assert!(store
                    .mark_job_run(&id, true, None, &meta, &Value::Null)
                    .unwrap());
            }
            let stored = store.get_job(&id).unwrap().unwrap();
            assert_eq!(stored["repeat"]["completed"], 1);
            assert_eq!(stored["state"], "completed");
            assert_eq!(stored["canonical_completions"], json!(["run-1"]));
        }

        #[test]
        fn output_stays_in_its_job_directory() {
            let home = Home::new();
            let store = CronStore::open(&home.0).unwrap();
            assert!(store.save_job_output("../other", "private", 1).is_err());
            let file = store.save_job_output("x", "result", 1).unwrap();
            assert_eq!(fs::read_to_string(&file).unwrap(), "result");
            assert_eq!(file.parent().unwrap(), store.cron_dir().join("output/x"));
        }

        #[test]
        fn repairs_legacy_records_but_preserves_unreadable_input() {
            let home = Home::new();
            let store = CronStore::open(&home.0).unwrap();
            let file = store.cron_dir().join("jobs.json");
            fs::write(&file, "\u{feff}{\"jobs\":{\"a\":{\"prompt\":\"one\ntwo\",\"repeat\":{\"completed\":-2}}}}").unwrap();
            let loaded = store.load_jobs().unwrap();
            assert_eq!(loaded[0]["id"], "a");
            assert_eq!(loaded[0]["prompt"], "one\ntwo");
            assert_eq!(loaded[0]["repeat"]["completed"], 0);
            assert!(
                !parse_jobs_file(&fs::read_to_string(&file).unwrap())
                    .unwrap()
                    .1
            );
            fs::write(&file, "{bad").unwrap();
            assert!(store.save_jobs(&[]).is_err());
            assert_eq!(fs::read_to_string(&file).unwrap(), "{bad");
        }

        #[test]
        fn stale_writer_preserves_new_ids_and_explicit_removal_sticks() {
            let home = Home::new();
            let store = CronStore::open(&home.0).unwrap();
            let a = json!({"id":"a","name":"same","prompt":"one"});
            let b = json!({"id":"b","name":"SAME","prompt":"two"});
            store.save_jobs(&[a.clone(), b]).unwrap();
            store.save_jobs(&[a]).unwrap();
            assert!(store.resolve_job_ref("Same").is_err());
            assert!(store.remove_job("a").unwrap());
            assert_eq!(store.resolve_job_ref("same").unwrap().unwrap()["id"], "b");
            assert!(!store.remove_job("a").unwrap());
        }

        #[test]
        fn concurrent_creates_survive_reopen() {
            let home = Home::new();
            let store = CronStore::open(&home.0).unwrap();
            std::thread::scope(|scope| {
                for i in 0..4 {
                    let store = &store;
                    scope.spawn(move || {
                        store.create_job(&json!({"prompt":format!("report {i}"),"schedule":"every 30m","paused":true})).unwrap();
                    });
                }
            });
            let reopened = CronStore::open(&home.0).unwrap();
            assert_eq!(reopened.list_jobs(false, true).unwrap().len(), 4);
            assert!(reopened.list_jobs(false, false).unwrap().is_empty());
        }

        #[test]
        fn operator_changes_cannot_forge_claims_or_reactivate_a_finished_job() {
            let home = Home::new();
            let store = CronStore::open(&home.0).unwrap();
            let job = store
                .create_job(&json!({"prompt":"report","schedule":"every 30m","name":"demo"}))
                .unwrap();
            let id = job["id"].as_str().unwrap();
            assert!(store
                .update_job(id, &json!({"fire_claim":{"by":"fake"}}))
                .is_err());
            assert!(store.update_job(id, &json!({"prompt":"  "})).is_err());
            store
                .update_job(id, &json!({"schedule":"every 45m"}))
                .unwrap();
            let paused = store
                .pause_job("DEMO", Some("maintenance"), true)
                .unwrap()
                .unwrap();
            assert_eq!(paused["state"], "paused");
            assert_eq!(paused["schedule"]["minutes"], 45);
            let resumed = store.resume_job(id).unwrap().unwrap();
            assert_eq!(resumed["enabled"], true);
            let mut triggered = store.trigger_job(id, Some("now")).unwrap().unwrap();
            assert_eq!(triggered["manual_run_prompt"], "now");
            triggered["enabled"] = false.into();
            triggered["state"] = "completed".into();
            store.save_jobs(&[triggered]).unwrap();
            assert!(store.resume_job(id).is_err());
            assert!(store.trigger_job(id, None).is_err());
        }
    }
}

pub fn parse_duration(input: &str) -> Result<i64, String> {
    let text = input.trim().to_ascii_lowercase();
    let unit = text.trim_start_matches(|c: char| c.is_ascii_digit());
    let digits = &text[..text.len() - unit.len()];
    let error = || {
        format!("Invalid duration '{text}'. Use '30m', '2h', '1d' or a bare unit such as 'hour'.")
    };
    let amount = if digits.is_empty() {
        1
    } else {
        digits.parse::<i64>().map_err(|_| error())?
    };
    let scale = match unit.trim_start() {
        "m" | "min" | "mins" | "minute" | "minutes" => 1,
        "h" | "hr" | "hrs" | "hour" | "hours" => 60,
        "d" | "day" | "days" => 1440,
        _ => return Err(error()),
    };
    amount.checked_mul(scale).ok_or_else(error)
}

fn parse_clock_time(text: &str) -> Option<(u8, u8)> {
    let (text, shift) = if let Some(t) = text.strip_suffix("am") {
        (t, Some(0))
    } else if let Some(t) = text.strip_suffix("pm") {
        (t, Some(12))
    } else {
        match text {
            "noon" | "midday" => return Some((12, 0)),
            "midnight" => return Some((0, 0)),
            _ => (text, None),
        }
    };
    let (h, m) = text.split_once(':').unwrap_or((text, "00"));
    if h.len() > 2 || m.len() != 2 || !h.bytes().chain(m.bytes()).all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut hour = h.parse::<u8>().ok()?;
    let minute = m.parse::<u8>().ok()?;
    if let Some(shift) = shift {
        if !(1..=12).contains(&hour) {
            return None;
        }
        hour = hour % 12 + shift;
    }
    (hour < 24 && minute < 60).then_some((hour, minute))
}

fn natural_every_to_cron(rest: &str) -> Option<String> {
    let expanded = rest.replace(',', " ");
    let mut tokens = expanded.split_whitespace().peekable();
    let dow = match *tokens.peek()? {
        "day" | "daily" | "everyday" => Some("*"),
        "weekday" | "weekdays" => Some("1-5"),
        "weekend" | "weekends" => Some("0,6"),
        _ => None,
    };
    let days = if let Some(dow) = dow {
        tokens.next();
        dow.to_owned()
    } else {
        let mut days = Vec::new();
        while let Some(&s) = tokens.peek() {
            let day = match s {
                "sunday" | "sun" => "0",
                "monday" | "mon" => "1",
                "tuesday" | "tue" | "tues" => "2",
                "wednesday" | "wed" | "weds" => "3",
                "thursday" | "thu" | "thur" | "thurs" => "4",
                "friday" | "fri" => "5",
                "saturday" | "sat" => "6",
                "and" => {
                    tokens.next();
                    continue;
                }
                _ => break,
            };
            tokens.next();
            if !days.contains(&day) {
                days.push(day);
            }
        }
        if days.is_empty() {
            return None;
        }
        days.join(",")
    };
    if tokens.peek() == Some(&"at") {
        tokens.next();
    }
    let (h, m) = parse_clock_time(&tokens.collect::<String>())?;
    Some(format!("{m} {h} * * {days}"))
}

struct CronFields {
    minute: Vec<usize>,
    hour: Vec<usize>,
    day: Vec<usize>,
    month: Vec<usize>,
    weekday: Vec<usize>,
    second: Vec<usize>,
    year: Option<Vec<usize>>,
    last_day: bool,
    day_any: bool,
    weekday_any: bool,
}

fn schedule_field(field: &str, min: usize, max: usize, names: &[&str]) -> Option<Vec<usize>> {
    let number = |v: &str| -> Option<usize> {
        if !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()) {
            v.parse::<usize>().ok().filter(|n| (min..=max).contains(n))
        } else {
            names
                .iter()
                .position(|s| s.eq_ignore_ascii_case(v))
                .map(|i| min + i)
        }
    };
    let mut included = vec![false; max + 1];
    for fragment in field.split(',') {
        let (range, step) = if let Some((r, n)) = fragment.split_once('/') {
            (r, n.parse::<usize>().ok().filter(|&s| s > 0)?)
        } else {
            (fragment, 1)
        };
        let (start, end) = if range == "*" {
            (min, max)
        } else if let Some((a, b)) = range.split_once('-') {
            (number(a)?, number(b)?)
        } else {
            let n = number(range)?;
            (n, if fragment.contains('/') { max } else { n })
        };
        let count = if start <= end {
            end - start + 1
        } else {
            max - start + 1 + end - min + 1
        };
        for off in (0..count).step_by(step) {
            let index = min + (start - min + off) % (max - min + 1);
            included[index] = true;
        }
    }
    Some((min..=max).filter(|&i| included[i]).collect())
}

impl CronFields {
    fn parse(expr: &str) -> Option<Self> {
        let fields: Vec<_> = expr.split_whitespace().take(8).collect();
        if !(5..=7).contains(&fields.len()) {
            return None;
        }
        let last_day = fields[2].eq_ignore_ascii_case("l");
        let day = if last_day {
            vec![]
        } else {
            schedule_field(fields[2], 1, 31, &[])?
        };
        let mut weekday = schedule_field(
            fields[4],
            0,
            7,
            &["sun", "mon", "tue", "wed", "thu", "fri", "sat"],
        )?;
        if weekday.contains(&7) && !weekday.contains(&0) {
            weekday.push(0);
        }
        Some(Self {
            minute: schedule_field(fields[0], 0, 59, &[])?,
            hour: schedule_field(fields[1], 0, 23, &[])?,
            day,
            weekday,
            month: schedule_field(
                fields[3],
                1,
                12,
                &[
                    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov",
                    "dec",
                ],
            )?,
            second: schedule_field(fields.get(5).copied().unwrap_or("0"), 0, 59, &[])?,
            year: if let Some(y) = fields.get(6) {
                Some(schedule_field(y, 1970, 2099, &[])?)
            } else {
                None
            },
            day_any: fields[2] == "*",
            weekday_any: fields[4] == "*",
            last_day,
        })
    }

    fn next_wall(&self, after: f64) -> Option<f64> {
        let base = after.floor() as i64;
        let first = base.div_euclid(86400);
        // Limit the search to the same 50-year horizon as the upstream iterator.
        for day in first..=first + 366 * 50 {
            let midnight = day * 86400;
            let iso = super::jobs_time::utc_iso(midnight as f64);
            let year = iso.get(0..4)?.parse::<usize>().ok()?;
            let month = iso.get(5..7)?.parse::<usize>().ok()?;
            let date = iso.get(8..10)?.parse::<usize>().ok()?;
            if !self.month.contains(&month)
                || self.year.as_ref().is_some_and(|yrs| !yrs.contains(&year))
            {
                continue;
            }
            let dom = self.day.contains(&date)
                || (self.last_day
                    && super::jobs_time::utc_iso((midnight + 86400) as f64).get(8..10)
                        == Some("01"));
            let dow = self.weekday.contains(&((day + 4).rem_euclid(7) as usize));
            let matches = if self.day_any || self.weekday_any {
                dom && dow
            } else {
                dom || dow
            };
            if !matches {
                continue;
            }
            for &hour in &self.hour {
                let h = midnight + hour as i64 * 3600;
                if h + 3599 <= base {
                    continue;
                }
                for &minute in &self.minute {
                    let m = h + minute as i64 * 60;
                    if m + 59 <= base {
                        continue;
                    }
                    for &second in &self.second {
                        let wall = m + second as i64;
                        if wall > base {
                            return Some(wall as f64);
                        }
                    }
                }
            }
        }
        None
    }
}

pub fn parse_schedule(input: &str, now: f64, timezone: Option<&str>) -> Result<Value, String> {
    use serde_json::json;
    let text = input.trim();
    let lower = text.to_ascii_lowercase();
    let every = lower.strip_prefix("every ").map(str::trim);
    let interval = |minutes: i64| json!({"kind":"interval","minutes":minutes,"display":format!("every {minutes}m")});
    if let Some(expr) = natural_every_to_cron(every.unwrap_or(&lower)) {
        return Ok(json!({"kind":"cron","expr":expr,"display":text}));
    }
    if let Some(rest) = every {
        return parse_duration(rest).map(interval);
    }
    if text.split_whitespace().take(5).count() == 5 {
        CronFields::parse(text).ok_or_else(|| format!("Invalid cron expression '{text}'"))?;
        return Ok(json!({"kind":"cron","expr":text,"display":text}));
    }
    if text.contains('T') || (text.get(4..5) == Some("-") && text.get(7..8) == Some("-")) {
        let run_at = super::jobs_time::schedule_timestamp(text, timezone)
            .ok_or_else(|| format!("Invalid timestamp '{text}'"))?;
        let display = format!("once at {}", run_at[..16].replace('T', " "));
        return Ok(json!({"kind":"once","run_at":run_at,"display":display}));
    }
    if lower.starts_with("in ") {
        let duration = text[3..].trim();
        let minutes = parse_duration(duration)?;
        let run_at = super::jobs_time::schedule_instant_iso(now + minutes as f64 * 60.0, timezone)
            .ok_or("Invalid one-shot timestamp")?;
        return Ok(json!({"kind":"once","run_at":run_at,"display":format!("once in {duration}")}));
    }
    parse_duration(text).map(interval).map_err(|_|format!("Invalid schedule '{text}'. Use '30m', 'in 30m', 'weekdays at 9am', a cron expression or an ISO timestamp."))
}

/// For a one-shot, after is the recovery scan time. Once fired, callers
/// must not rearm the job while it remains inside the grace window.
pub fn compute_next_run(schedule: &Value, after: f64, timezone: Option<&str>) -> Option<String> {
    use super::jobs_time;
    if !after.is_finite() {
        return None;
    }
    match schedule.get("kind")?.as_str()? {
        "once" => {
            let run_at = schedule["run_at"].as_str()?;
            let due = jobs_time::oneshot_instant(run_at, timezone)?;
            (after - due <= super::missed_runs::ONESHOT_GRACE_SECONDS as f64)
                .then(|| run_at.to_owned())
        }
        "interval" => {
            let next = after + schedule["minutes"].as_f64()? * 60.0;
            if !next.is_finite() || next <= after {
                return None;
            }
            jobs_time::schedule_instant_iso(next, timezone)
        }
        "cron" => {
            let cron = CronFields::parse(schedule["expr"].as_str()?)?;
            let mut wall = jobs_time::schedule_wall(after, timezone)?;
            for _ in 0..2 {
                wall = cron.next_wall(wall)?;
                if let Some(next) = jobs_time::schedule_candidate(wall, after, timezone) {
                    return Some(next);
                }
            }
            None
        }
        _ => None,
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("AMATERAS_MACHINE_ID", InputType::Text, None)]
};

crate::hermes_cli::config::readers! {
    Cfg {
        cron => {},
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct CronStorePaths {
        cron_dir: std::path::PathBuf,
        jobs_file: std::path::PathBuf,
        output_dir: std::path::PathBuf,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        jobs => [],
    }
    Item {
        id,
    }
    Job {
        enabled => true,
        failure_streak || 0,
        fire_claim,
        grace_minutes,
        last_error,
        last_run_at,
        last_status,
        manual_run_at,
        model,
        name,
        next_run_at,
        paused_at,
        prompt,
        run_claim,
        schedule_display,
        script,
        skill,
        skills,
        state,
        timezone,
    }
}

pub const CRONITER_RETRY_SECONDS: f64 = 60.0;
pub const TICKER_INTERVAL_SECONDS: usize = 60;
pub const JOBS_LOCK_TIMEOUT_SECONDS: f64 = 30.0;
pub const ONESHOT_RUN_CLAIM_TTL_SECONDS: usize = 1800;
pub const DEFAULT_CRON_INACTIVITY_TIMEOUT: f64 = 600.0;
pub const MIN_GRACE_SECONDS: usize = 120;
pub const MAX_GRACE_SECONDS: usize = 7200;
pub const LATE_DISPATCH_TOLERANCE_SECONDS: usize = 300;
pub const SAVE_JOBS_MERGE_ATTEMPTS: usize = 5;
pub const COMPLETED_ONESHOT_RETENTION_DAYS: usize = 7;
pub const CRON_OUTPUT_DEFAULT_KEEP: usize = 50;

crate::native::inputs::fields! {
    @module runtime_inputs;
    DiskJob {
        id,
    }
}

crate::native::inputs::required! {
    Claim {
        at,
    }
    DiskJob {
        id,
    }
    Job {
        id,
        next_run_at,
        schedule,
    }
    JobRef {
        id,
    }
    Normalized {
        skills,
    }
    ParsedSchedule {
        kind,
    }
    Rep {
        completed,
    }
    Repeat {
        completed,
    }
    Rj {
        id,
    }
    Updated {
        schedule,
    }
    Updates {
        next_run_at,
        provider,
        repeat,
        schedule,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Rep {
        completed ["completed"],
    }
    Schedule {
        t ["T"],
    }
    Updates {
        jitter_seconds ["jitter_seconds"],
        model ["model"],
        pinned ["pinned"],
        repeat ["repeat"],
        schedule ["schedule"],
        timezone ["timezone"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Job {
        name_or_id ["name", "id"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        cron => {},
    }
    Claim {
        at,
        by,
        outage,
    }
    Job {
        spread_seconds ["_spread_seconds"] || 0,
    }
    JobRef {
        timezone,
    }
    NewSchedule {
        kind,
    }
    Normalized {
        id,
        name,
        prompt,
        script,
        skill,
        skills,
    }
    ParsedSchedule {
        kind,
        run_at,
    }
    Repeat {
        completed => 0,
        times,
    }
    Rj {
        id,
        last_run_at,
        paused_at,
        paused_reason,
        schedule,
        state,
    }
    Schedule {
        expr,
        kind,
        minutes,
    }
    Updated {
        grace_minutes,
        monitor_script || null,
        monitor_url || null,
        next_run_at,
        no_agent,
        schedule || {},
        script,
        state,
        timezone,
    }
}

crate::native::inputs::edits! {
    Job {
        pop_last_fire_error remove ["last_fire_error"] => null,
        pop_manual_run_at remove ["manual_run_at"] => null,
        pop_manual_run_prompt remove ["manual_run_prompt"] => null,
        pop_manual_run_restore_at remove ["manual_run_restore_at"] => null,
        pop_pending_slot remove ["pending_slot"] => null,
        pop_preflight_alerted remove ["preflight_alerted"] => null,
    }
    Repeat {
        setdefault_completed insert ["completed"] => 0,
    }
    Rj {
        pop_job_id remove ["job_id"] => null,
        pop_pending_slot remove ["pending_slot"] => null,
    }
    Updated {
        pop_pending_slot remove ["pending_slot"] => null,
    }
    Updates {
        pop_pinned remove ["pinned"],
    }
}

crate::native::inputs::assign! {
    Claim {
        set_at ["at"],
        set_outage ["outage"] => true,
    }
    Claimed {
        set_unstarted_undo ["_unstarted_undo"],
    }
    Fields {
        set_state ["state"] => "scheduled",
    }
    Job {
        set_canonical_completions ["canonical_completions"],
        set_failure_streak ["failure_streak"],
        set_fire_claim ["fire_claim"],
        set_last_delivery_error ["last_delivery_error"],
        set_last_dispatch ["last_dispatch"],
        set_last_error ["last_error"],
        set_last_failure ["last_failure"],
        set_last_fire_error ["last_fire_error"],
        set_last_run_at ["last_run_at"],
        set_last_run_silent ["last_run_silent"],
        set_last_status ["last_status"],
        set_latest_execution ["latest_execution"],
        set_live_execution ["live_execution"],
        set_next_run_at ["next_run_at"],
        set_run_claim ["run_claim"],
        set_scheduled_instant ["_scheduled_instant"],
        set_skill ["skill"],
        set_skills ["skills"],
        set_state ["state"],
    }
    Normalized {
        set_name ["name"],
        set_schedule_display ["schedule_display"],
        set_skill ["skill"],
        set_skills ["skills"],
        set_state ["state"],
    }
    Rep {
        set_completed ["completed"],
    }
    Repeat {
        set_completed ["completed"],
        set_times ["times"],
    }
    Rj {
        set_id ["id"],
        set_paused_at ["paused_at"],
        set_paused_reason ["paused_reason"],
        set_schedule ["schedule"] => {},
    }
    Updated {
        set_next_run_at ["next_run_at"],
        set_schedule ["schedule"],
        set_schedule_display ["schedule_display"],
    }
    Updates {
        set_next_run_at ["next_run_at"],
        set_repeat ["repeat"],
        set_schedule ["schedule"],
    }
}

crate::native::inputs::checks! {
    Job {
        has_last_error ["last_error"] truthy,
        last_run_at_is_not_null ["last_run_at"] ne => null,
        last_status_is_not_error ["last_status"] ne => "error",
        run_claim_is_not_null ["run_claim"] ne => null,
        state_is_error ["state"] eq => "error",
        state_is_not_paused ["state"] ne => "paused",
    }
    ParsedSchedule {
        kind_is_not_once ["kind"] ne => "once",
        kind_is_once ["kind"] eq => "once",
    }
    Rj {
        has_id ["id"] truthy,
        has_paused_at ["paused_at"] truthy,
        has_paused_reason ["paused_reason"] truthy,
        state_is_not_completed ["state"] ne => "completed",
    }
    Schedule {
        kind_is_not_cron ["kind"] ne => "cron",
        kind_is_not_once ["kind"] ne => "once",
        kind_is_once ["kind"] eq => "once",
    }
    Updated {
        enabled_is_true ["enabled"] eq => true,
        next_run_at_is_not_null ["next_run_at"] ne => null,
        state_is_not_paused ["state"] ne => "paused",
        state_is_paused ["state"] eq => "paused",
    }
}

crate::native::inputs::normalized! {
    Job {
        prompt_strip ["prompt"] trim false false,
        schedule_display_strip ["schedule_display"] trim false false,
        script_strip ["script"] trim false false,
        state_strip ["state"] trim false false,
    }
    Normalized {
        name_strip ["name"] trim false false,
        script_strip ["script"] trim false false,
    }
}

#[cfg(test)]
mod schedule_tests {
    use super::*;
    const UTC: Option<&str> = Some("UTC");
    #[test]
    fn intervals_and_delays() {
        assert_eq!(parse_duration("hour"), Ok(60));
        assert_eq!(parse_duration("2 DAYS"), Ok(2880));
        assert!(parse_duration("10s").is_err());
        assert!(parse_duration("99999999999999999999d").is_err());
        assert_eq!(
            parse_schedule("every 2h", 0.0, UTC),
            parse_schedule("120m", 0.0, UTC)
        );
        let once = parse_schedule("in 30m", 0.0, UTC).unwrap();
        assert_eq!(once["run_at"], "1970-01-01T00:30:00+00:00");
        assert!(compute_next_run(&once, 1920.0, UTC).is_some());
        assert!(compute_next_run(&once, 1921.0, UTC).is_none());
    }
    #[test]
    fn clock_phrases() {
        let phrase = parse_schedule("Every Mon, Wed and Mon at 9:15 pm", 0.0, UTC).unwrap();
        assert_eq!(phrase["expr"], "15 21 * * 1,3");
        assert_eq!(
            parse_schedule("weekends at midnight", 0.0, UTC).unwrap()["expr"],
            "0 0 * * 0,6"
        );
        assert!(parse_schedule("every day at 25:00", 0.0, UTC).is_err());
        assert!(parse_schedule("*/0 * * * *", 0.0, UTC).is_err());
    }
    #[test]
    fn cron_dates() {
        for (expr, expected) in [
            ("0 9 * JAN MON-FRI", "1970-01-01T09:00:00+00:00"),
            ("*/15 * * * *", "1970-01-01T00:15:00+00:00"),
            ("0 0 29 2 *", "1972-02-29T00:00:00+00:00"),
            ("0 0 2 * SUN", "1970-01-02T00:00:00+00:00"),
            ("0 0 L * *", "1970-01-31T00:00:00+00:00"),
            ("0 0 * * * 15", "1970-01-01T00:00:15+00:00"),
        ] {
            let schedule = parse_schedule(expr, 0.0, UTC).unwrap();
            assert_eq!(
                compute_next_run(&schedule, 0.0, UTC).as_deref(),
                Some(expected),
                "{expr}"
            );
        }
        let once = parse_schedule("2026-02-03T14:00+09:00", 0.0, UTC).unwrap();
        assert_eq!(once["run_at"], "2026-02-03T14:00:00+09:00");
    }
    #[test]
    fn zone_fold_and_elapsed_duration() {
        let tz = Some("America/New_York");
        if super::super::jobs_time::schedule_wall(0.0, tz).is_none() {
            return;
        }
        let base = super::super::jobs_time::parse_iso("2025-11-02T01:05:00-05:00").unwrap();
        let schedule = parse_schedule("30 1 * * *", base, tz).unwrap();
        assert_eq!(
            compute_next_run(&schedule, base, tz).as_deref(),
            Some("2025-11-02T01:30:00-05:00")
        );
        let base = super::super::jobs_time::parse_iso("2025-03-09T01:30:00-05:00").unwrap();
        assert_eq!(
            parse_schedule("in 1h", base, tz).unwrap()["run_at"],
            "2025-03-09T03:30:00-04:00"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn contradictory_pause_blocks_execution() {
        let job = json!({"enabled":true,"state":"paused"});
        assert!(!is_job_runnable(&job));
        assert_eq!(effective_job_state(&job), "scheduled");
        assert_eq!(
            effective_job_state(&json!({"enabled":false,"state":"completed"})),
            "completed"
        );
        assert_eq!(effective_job_state(&json!({"enabled":false})), "paused");
    }
}
