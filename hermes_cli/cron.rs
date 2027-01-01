//! Local cron administration. This command never starts the scheduler, a model, or a delivery worker.
use super::subcommands::{_shared::Parsed, cron as parser};
use crate::amateras_constants::get_amateras_home;
use crate::cron::{
    delivery_outcome::reported_outcomes,
    delivery_queue::DeliveryQueue,
    executions::Ledger,
    incidents::Incidents,
    job_args::{apply_continuity, canonical_skills},
    jobs::{effective_job_state, is_job_runnable, CronStore},
    jobs_time::{normalize_grace_minutes, now_epoch, parse_aware, zone_for_job},
    notepad::Notepad,
    occurrences::spread_offset_seconds,
    prompt_scan::scan_cron_prompt,
};
use serde_json::{json, Value};
use std::path::Path;

const OVERDUE_GRACE_SECONDS: f64 = 15.0 * 60.0;

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("")
}

fn line(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

fn summary(job: &Value) -> String {
    let next = job["next_run_at"].as_str().unwrap_or("-");
    let repeat = job["repeat"]["times"].as_u64().map_or_else(
        || "unlimited".to_owned(),
        |n| format!("{}/{n}", job["repeat"]["completed"].as_u64().unwrap_or(0)),
    );
    let mut out = format!(
        "{} [{}] {}\n  Schedule: {}  Repeat: {repeat}\n  Next run: {}",
        line(text(job, "id")),
        line(&effective_job_state(job)),
        line(text(job, "name")),
        line(text(job, "schedule_display")),
        line(next)
    );
    for (label, key) in [
        ("Timezone", "timezone"),
        ("Last status", "last_status"),
        ("Last run", "last_run_at"),
    ] {
        if let Some(value) = job[key].as_str().filter(|s| !s.is_empty()) {
            out.push_str(&format!("\n  {label}: {}", line(value)));
        }
    }
    if let Some(status) = job["latest_execution"]["status"].as_str() {
        out.push_str(&format!("\n  Execution: {}", line(status)));
    }
    let skills = canonical_skills(&job["skill"], &job["skills"]);
    if !skills.is_empty() {
        out.push_str(&format!("\n  Skills: {}", line(&skills.join(", "))));
    }
    out
}

pub fn format_lateness(seconds: f64) -> String {
    if !seconds.is_finite() {
        return "?".into();
    }
    let seconds = seconds.max(0.0) as u64;
    if seconds < 60 {
        return format!("{seconds}s");
    }
    let days = seconds / 86400;
    let hours = seconds / 3600 % 24;
    let minutes = if days > 0 { 0 } else { seconds / 60 % 60 };
    [(days, "d"), (hours, "h"), (minutes, "m")]
        .into_iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, unit)| format!("{n}{unit}"))
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn doctor_issues_for_job(home: &Path, job: &Value, now: f64) -> Vec<String> {
    let mut issues = Vec::new();
    if !matches!(
        text(job, "last_status")
            .trim()
            .to_ascii_lowercase()
            .as_str(),
        "" | "ok" | "delivery_failed" | "delivery_queued"
    ) {
        issues.push("last run failed".into());
    }
    if !text(job, "last_delivery_error").trim().is_empty() {
        issues.push("last result was not delivered".into());
    }
    if matches!(&job["last_delivery_unverified"], Value::Bool(true))
        || job["last_delivery_unverified"]
            .as_array()
            .is_some_and(|a| !a.is_empty())
        || !text(job, "last_delivery_unverified").is_empty()
    {
        issues.push("last delivery unverified".into());
    }
    let dispatch = &job["last_dispatch"];
    if matches!(text(dispatch, "kind"), "catch_up" | "late") {
        let late = format_lateness(dispatch["lateness_seconds"].as_f64().unwrap_or(0.0));
        issues.push(format!("last dispatch was {late} late"));
    }
    if !text(&job["last_fire_error"], "detail").is_empty() {
        issues.push("missed scheduled dispatch".into());
    }
    if is_job_runnable(job) && job["state"] != "completed" {
        let next = text(job, "next_run_at");
        if let Some(at) = parse_aware(next) {
            let dir = home.join("cron");
            let offset = if dir
                .join("spread_salt")
                .symlink_metadata()
                .is_ok_and(|m| m.is_file())
            {
                spread_offset_seconds(job, next, &dir, None)
            } else {
                0
            };
            let late = now - at - offset as f64;
            if late > OVERDUE_GRACE_SECONDS {
                issues.push(format!("next run is {} overdue", format_lateness(late)));
            }
        } else if next.is_empty() {
            issues.push("active job has no next_run_at".into());
        } else {
            issues.push("invalid next_run_at".into());
        }
    }
    let script = text(job, "script").trim();
    if script.is_empty() && job["no_agent"] == true {
        issues.push("no-agent job has no script".into());
    }
    for key in ["script", "monitor_script"] {
        let value = text(job, key).trim();
        if value.is_empty() {
            continue;
        }
        let scripts = home.join("scripts");
        let valid = !scripts.is_symlink()
            && scripts.canonicalize().is_ok_and(|root| {
                root.join(value)
                    .canonicalize()
                    .is_ok_and(|file| file.starts_with(&root) && file.is_file())
            });
        if !valid {
            issues.push(format!(
                "{key} unavailable or outside the profile scripts directory"
            ));
        }
    }
    if !text(job, "workdir").is_empty() && !Path::new(text(job, "workdir")).is_dir() {
        issues.push("workdir not found".into());
    }
    if !text(job, "timezone").is_empty() && zone_for_job(job).is_none() {
        issues.push("invalid timezone".into());
    }
    if !job["grace_minutes"].is_null() {
        if normalize_grace_minutes(&job["grace_minutes"]).is_err() {
            issues.push("invalid grace_minutes".into());
        } else if job["schedule"]["kind"] != "cron" {
            issues.push("grace_minutes has no effect on non-cron schedules".into());
        }
    }
    issues
}

fn doctor(home: &Path, store: &CronStore) -> Result<String, String> {
    let jobs = store.list_jobs(false, false)?;
    let now = now_epoch();
    let mut rows = Vec::new();
    let mut count = 0;
    for job in &jobs {
        let issues = doctor_issues_for_job(home, job, now);
        if !issues.is_empty() {
            count += issues.len();
            rows.push(format!(
                "{} {}\n  - {}",
                line(text(job, "id")),
                line(text(job, "name")),
                issues.join("\n  - ")
            ));
        }
    }
    if rows.is_empty() {
        Ok(format!(
            "Cron doctor found no issues. Checked {} active job(s).",
            jobs.len()
        ))
    } else {
        Err(format!(
            "Cron doctor found {count} issue(s) across {} job(s):\n{}",
            rows.len(),
            rows.join("\n")
        ))
    }
}

fn runs(home: &Path, args: &Value) -> Result<String, String> {
    let ledger = Ledger::open(home)?;
    let records = ledger
        .list_executions(
            args["job_id"].as_str(),
            args["limit"].as_i64().unwrap_or(20),
            None,
        )
        .map_err(|e| e.to_string())?;
    if records.is_empty() {
        return Ok("No cron execution attempts recorded.".into());
    }
    let queue = home
        .join("cron/deliveries.db")
        .is_file()
        .then(|| DeliveryQueue::open(home).ok())
        .flatten();
    let outcomes = reported_outcomes(&records, queue.as_ref());
    Ok(records
        .iter()
        .map(|row| {
            let delivery = outcomes
                .get(&row.id)
                .and_then(Option::as_deref)
                .unwrap_or("-");
            line(&format!(
                "{}  {:<9}  delivery={delivery}  job={}  source={}  {}",
                row.id, row.status, row.job_id, row.source, row.claimed_at
            ))
        })
        .collect::<Vec<_>>()
        .join("\n"))
}

fn incidents(home: &Path, args: &Value) -> Result<String, String> {
    let db = Incidents::open(home)?;
    let id = text(args, "incident_id");
    if args["incident_action"] == "ack" {
        if id.is_empty() {
            return Err("Incident ID required".into());
        }
        return if db.ack_incident(id).map_err(|e| e.to_string())? {
            Ok(format!("Incident {} acknowledged (closed).", line(id)))
        } else {
            Ok("Incident not found or already closed.".into())
        };
    }
    if !id.is_empty() {
        return Err("Unexpected incident ID".into());
    }
    let rows = db
        .list_incidents(args["state"].as_str())
        .map_err(|e| e.to_string())?;
    if rows.is_empty() {
        return Ok("No cron failure incidents recorded.".into());
    }
    Ok(rows
        .iter()
        .map(|r| {
            line(&format!(
                "{} [{}] job={} type={} first={} last={}",
                text(r, "id"),
                text(r, "state"),
                text(r, "job_id"),
                text(r, "failure_type"),
                text(r, "first_seen_at"),
                text(r, "last_seen_at")
            ))
        })
        .collect::<Vec<_>>()
        .join("\n"))
}

fn notepad(home: &Path, args: &Value) -> Result<String, String> {
    let notes = Notepad::new(home);
    let id = text(args, "job_id");
    if id.is_empty() {
        return Err("A job ID is required".into());
    }
    let action = text(args, "notepad_action");
    if action == "list" {
        if !args["key"].is_null() {
            return Err("Unexpected notepad key".into());
        }
        let rows = notes.list_notes(id)?;
        if rows.is_empty() {
            return Ok("Notepad is empty.".into());
        }
        return Ok(rows
            .iter()
            .map(|row| {
                format!(
                    "{} = {}\n  updated: {}",
                    line(text(row, "key")),
                    line(text(row, "value")),
                    line(text(row, "updated_at"))
                )
            })
            .collect::<Vec<_>>()
            .join("\n"));
    }
    let key = args["key"].as_str().ok_or("Notepad key required")?;
    if action != "set" && !args["value"].is_null() {
        return Err("Unexpected notepad value".into());
    }
    match action {
        "get" => notes
            .get_note(id, key)?
            .ok_or_else(|| "Notepad key not found".into()),
        "set" => {
            notes.set_note(
                id,
                key,
                args["value"].as_str().ok_or("Notepad value required")?,
            )?;
            Ok("Notepad key set.".into())
        }
        "delete" if notes.delete_note(id, key)? => Ok("Notepad key deleted.".into()),
        "delete" => Err("Notepad key not found".into()),
        _ => Err("Invalid notepad action".into()),
    }
}

fn local_only(fields: &Value) -> Result<(), String> {
    for key in ["deliver", "failure_deliver"] {
        if !(fields[key].is_null() || matches!(fields[key].as_str(), Some("" | "local"))) {
            return Err("Only local cron delivery is supported by this command".into());
        }
    }
    if !fields["monitor_url"].is_null() && fields["monitor_url"] != "" {
        return Err("URL monitors require a separately authorized host".into());
    }
    if !fields["base_url"].is_null() && fields["base_url"] != "" {
        return Err("Custom endpoints require an authorized host".into());
    }
    if !fields["provider"].is_null() {
        let provider = text(fields, "provider");
        if !provider.is_empty() && !crate::providers::ADOPTED_PROVIDERS.contains(&provider) {
            return Err("Unsupported model provider".into());
        }
    }
    Ok(())
}

fn job_fields(args: &Value, previous: Option<&Value>) -> Result<Value, String> {
    let old = previous.unwrap_or(&Value::Null);
    let mut fields = json!({});
    for key in [
        "schedule",
        "prompt",
        "name",
        "deliver",
        "failure_deliver",
        "repeat",
        "script",
        "workdir",
        "model",
        "monitor_script",
        "monitor_url",
        "no_agent",
        "reasoning_effort",
        "timezone",
        "grace_minutes",
        "jitter_seconds",
        "catch_up",
        "wrap_response",
        "paused",
        "paused_reason",
    ] {
        if !args[key].is_null() {
            fields[key] = args[key].clone();
        }
    }
    if !args["model_provider"].is_null() {
        fields["provider"] = args["model_provider"].clone();
    }
    if !args["interpreter"].is_null() {
        if previous.is_some() {
            return Err("Changing interpreter requires creating a new job".into());
        }
        fields["interpreter"] = args["interpreter"].clone();
    }
    if args["pinned"] == true && text(args, "model").trim().is_empty() {
        return Err("Specify --model when pinning a local job".into());
    }
    if args["pinned"] == false {
        if !args["model"].is_null() || !args["model_provider"].is_null() {
            return Err("--unpin cannot be combined with --model or --provider".into());
        }
        fields["model"] = Value::Null;
        fields["provider"] = Value::Null;
    }
    if let Some(enabled) = args["continuity"].as_bool() {
        fields["context_from"] = json!(apply_continuity(&old["context_from"], enabled));
    }
    if args["clear_skills"] == true {
        fields["skills"] = json!([]);
    } else if !args["skills"].is_null() {
        fields["skills"] = json!(canonical_skills(&Value::Null, &args["skills"]));
    } else if !args["add_skills"].is_null() || !args["remove_skills"].is_null() {
        let mut skills = canonical_skills(&old["skill"], &old["skills"]);
        let remove = canonical_skills(&Value::Null, &args["remove_skills"]);
        skills.retain(|s| !remove.contains(s));
        for name in canonical_skills(&Value::Null, &args["add_skills"]) {
            if !skills.contains(&name) {
                skills.push(name);
            }
        }
        fields["skills"] = json!(skills);
    }
    scan_cron_prompt(text(&fields, "prompt"))?;
    local_only(&fields)?;
    if previous.is_some() && fields.as_object().is_none_or(|map| map.is_empty()) {
        return Err("No job changes supplied".into());
    }
    Ok(fields)
}

fn manage(home: &Path, args: &Value) -> Result<String, String> {
    let command = args["cron_command"].as_str().unwrap_or("list");
    if matches!(command, "run" | "tick") || args["run_now"] == true || args["accept_hooks"] == true
    {
        return Err("Execution and hooks require a separately authorized scheduler".into());
    }
    if !home.is_absolute() {
        return Err("AMATERAS_HOME must be absolute".into());
    }
    let dir = home.join("cron");
    for name in [
        "jobs.json",
        ".jobs-lock.sqlite",
        "notepad.db",
        "executions.db",
        "deliveries.db",
    ] {
        if ["", "-wal", "-shm", "-journal"]
            .iter()
            .any(|suffix| dir.join(format!("{name}{suffix}")).is_symlink())
        {
            return Err("Refusing a symlinked cron store".into());
        }
    }
    let store = CronStore::open(home)?;
    match command {
        "list" => {
            let jobs = store.list_jobs(args["all"] == true, true)?;
            if jobs.is_empty() {
                return Ok("No scheduled jobs. Use amateras cron create to add one.".into());
            }
            Ok(jobs.iter().map(summary).collect::<Vec<_>>().join("\n\n"))
        }
        "status" => {
            let jobs = store.list_jobs(true, true)?;
            let active = jobs.iter().filter(|j| is_job_runnable(j)).count();
            let paused = jobs
                .iter()
                .filter(|j| effective_job_state(j) == "paused")
                .count();
            let running = jobs
                .iter()
                .filter(|j| j["live_execution"].is_object())
                .count();
            Ok(format!("Jobs: {}  Active: {active}  Paused: {paused}  In flight: {running}\nScheduler liveness not checked.", jobs.len()))
        }
        "doctor" => doctor(home, &store),
        "runs" | "history" => runs(home, args),
        "incidents" => incidents(home, args),
        "notepad" => notepad(home, args),
        "create" | "add" => {
            let fields = job_fields(args, None)?;
            let job = store.create_job(&fields)?;
            Ok(format!("Created job: {}", summary(&job)))
        }
        "edit" | "pause" | "resume" | "cancel" | "remove" | "rm" | "delete" => {
            let job = store
                .resolve_job_ref(text(args, "job_id"))?
                .ok_or("Job not found")?;
            let id = job["id"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or("Missing job ID")?;
            if command == "cancel" {
                let result = store.cancel_job_run(id, args["reason"].as_str())?;
                return if result["cancelled"] == true {
                    Ok(format!(
                        "Cancel requested for {} (execution {})",
                        line(id),
                        line(text(&result, "execution_id"))
                    ))
                } else {
                    Ok(format!("Nothing to cancel for {}", line(id)))
                };
            }
            if matches!(command, "remove" | "rm" | "delete") {
                return if store.remove_job(id)? {
                    Ok(format!("Removed job: {}", line(id)))
                } else {
                    Err("Job not found".into())
                };
            }
            let (label, result) = match command {
                "pause" => ("Paused", store.pause_job(id, None, false)?),
                "resume" => {
                    local_only(&job)?;
                    scan_cron_prompt(text(&job, "prompt"))?;
                    if let Some(at) = args["run_at"].as_str() {
                        ("Re-armed", store.rearm_oneshot(id, at)?)
                    } else {
                        ("Resumed", store.resume_job(id)?)
                    }
                }
                _ => {
                    let fields = job_fields(args, Some(&job))?;
                    let mut merged = job.clone();
                    for (key, value) in fields.as_object().into_iter().flatten() {
                        merged[key.as_str()] = value.clone();
                    }
                    local_only(&merged)?;
                    ("Updated", store.update_job(id, &fields)?)
                }
            };
            Ok(format!(
                "{label} job: {}",
                summary(&result.ok_or("Job not found")?)
            ))
        }
        _ => Err("Unknown cron command".into()),
    }
}

fn run_with_home(
    words: &[&str],
    home: impl FnOnce() -> Result<std::path::PathBuf, String>,
) -> Result<String, (i32, String)> {
    let argv: Vec<_> = std::iter::once("cron")
        .chain(words.iter().copied())
        .collect();
    match parser::parse(&argv).map_err(|e| (2, e))? {
        Parsed::Help(s) => Ok(s),
        Parsed::Args(args) => manage(&home().map_err(|e| (1, e))?, &args).map_err(|e| (1, e)),
    }
}

pub fn run(words: &[&str]) -> Result<String, (i32, String)> {
    run_with_home(words, get_amateras_home)
}

crate::native::inputs::fields! {
    @module result_inputs;
    Job {
        delegation_id,
        deliver,
        enabled => true,
        executed,
        execution_mode,
        execution_skipped || "It will run on the next scheduler tick.",
        execution_success,
        failure_streak || 0,
        grace_minutes,
        interpreter,
        jitter_seconds,
        last_delivery_queued,
        last_delivery_unverified,
        last_dispatch,
        last_error || "unknown error",
        last_failure,
        last_fire_error,
        latest_execution || {},
        monitor_script,
        monitor_state || {},
        monitor_url,
        no_agent,
        repeat || {},
        skill,
        skills,
        state,
        timezone,
    }
    Record {
        error,
    }
    Result {
        cancelled,
        detail => "",
        error => "unknown error",
        pid,
        removed_job || {},
        skills,
        success,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    MonState {
        last_changed_at,
    }
    RepeatInfo {
        completed => 0,
        times,
    }
}

crate::native::inputs::required! {
    FireErr {
        detail,
    }
    Inc {
        id,
        job_id,
        state,
    }
    Job {
        delegation_id,
        grace_minutes,
        jitter_seconds,
        last_delivery_error,
        last_status,
        skill,
        timezone,
    }
    LastFailure {
        detail,
    }
    Note {
        key,
        updated_at,
        value,
    }
    Record {
        error,
        id,
    }
    Report {
        error,
        fix,
        since,
        store,
    }
    Result {
        execution_id,
        job,
        job_id,
        name,
        next_run_at,
        schedule,
        skills,
    }
    Updated {
        job_id,
        name,
        schedule,
        skills,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Job {
        monitor_script_or_monitor_url ["monitor_script", "monitor_url"],
    }
    Result {
        job_or_removed_job ["job", "removed_job"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Dispatch {
        kind,
        lateness_seconds => 0,
    }
    FireErr {
        detail,
    }
    Inc {
        error || "",
        failure_type => "unknown",
        output_file,
    }
    LastFailure {
        detail,
    }
    Updated {
        skills,
    }
}

crate::native::inputs::checks! {
    Job {
        execution_mode_is_background ["execution_mode"] eq => "background",
        execution_mode_is_not_background ["execution_mode"] ne => "background",
        execution_success_is_false ["execution_success"] eq => false,
        grace_minutes_is_not_null ["grace_minutes"] ne => null,
        has_delegation_id ["delegation_id"] truthy,
        has_executed ["executed"] truthy,
        has_execution_success ["execution_success"] truthy,
        has_last_delivery_error ["last_delivery_error"] truthy,
        has_no_agent ["no_agent"] truthy,
        has_timezone ["timezone"] truthy,
        last_status_is_cancelled ["last_status"] eq => "cancelled",
        last_status_is_not_cancelled ["last_status"] ne => "cancelled",
    }
    Record {
        has_error ["error"] truthy,
    }
    Result {
        has_cancelled ["cancelled"] truthy,
        has_skills ["skills"] truthy,
        has_success ["success"] truthy,
    }
}

crate::native::inputs::normalized! {
    Inc {
        error_strip ["error"] trim false true => "",
    }
    Job {
        last_delivery_error_strip ["last_delivery_error"] trim true true => "",
        last_error_strip ["last_error"] trim true true => "unknown error",
        last_status_strip_lower ["last_status"] trim_lower true true => "",
        next_run_at_strip ["next_run_at"] trim true true => "",
        script_strip ["script"] trim true true => "",
        workdir_strip ["workdir"] trim true true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn in_profile(test: impl FnOnce(&Path)) {
        struct Profile(std::path::PathBuf);
        impl Drop for Profile {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let seq = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "amateras-cron-cli-{}-{stamp}-{seq}",
            std::process::id()
        ));
        std::fs::create_dir(&dir).unwrap();
        let profile = Profile(dir);
        test(&profile.0);
    }

    #[test]
    fn help_and_invalid_input_need_no_profile() {
        assert!(run_with_home(&["--help"], || panic!()).is_ok());
        assert_eq!(run_with_home(&["unknown"], || panic!()).unwrap_err().0, 2);
    }

    #[test]
    fn local_lifecycle_and_skill_edits() {
        in_profile(|home| {
            let run = |words: &[&str]| run_with_home(words, || Ok(home.to_owned())).unwrap();
            run(&[
                "add",
                "every 30m",
                "report",
                "--name",
                "demo",
                "--paused",
                "--skill",
                "alpha",
            ]);
            assert!(run(&[]).contains("[paused]"));
            run(&[
                "edit",
                "demo",
                "--add-skill",
                "beta",
                "--add-skill",
                "beta",
                "--remove-skill",
                "alpha",
                "--continuity",
            ]);
            let row = CronStore::open(home)
                .unwrap()
                .resolve_job_ref("demo")
                .unwrap()
                .unwrap();
            assert_eq!(row["skills"], json!(["beta"]));
            assert_eq!(row["context_from"], json!(["self"]));
            run(&["resume", "demo"]);
            assert!(run(&["status"]).contains("Active: 1"));
            run(&["pause", "demo"]);
            assert!(run(&["cancel", "demo"]).contains("Nothing to cancel"));
            run(&["rm", "demo"]);
            assert!(run(&["list", "--all"]).contains("No scheduled jobs"));
        });
    }

    #[test]
    fn durable_notes_and_empty_histories() {
        in_profile(|home| {
            let run = |words: &[&str]| run_with_home(words, || Ok(home.to_owned())).unwrap();
            run(&["notepad", "job", "set", "k", "メモ"]);
            assert_eq!(run(&["notepad", "job", "get", "k"]), "メモ");
            assert!(run(&["notepad", "job"]).contains("k = メモ"));
            run(&["notepad", "job", "delete", "k"]);
            assert!(run(&["history"]).contains("No cron execution"));
            assert!(run(&["incidents"]).contains("No cron failure"));
        });
    }

    #[test]
    fn rejects_execution_and_nonlocal_configuration() {
        in_profile(|home| {
            for words in [
                &["tick"][..],
                &["run", "job"],
                &["resume", "job", "--run-now"],
                &["create", "every 30m", "report", "--deliver", "external"],
                &[
                    "create",
                    "every 30m",
                    "report",
                    "--monitor-url",
                    "https://example.org",
                ],
            ] {
                assert!(run_with_home(words, || Ok(home.to_owned())).is_err());
            }
            assert!(CronStore::open(home)
                .unwrap()
                .list_jobs(true, true)
                .unwrap()
                .is_empty());
        });
    }

    #[test]
    fn doctor_grace_and_lateness() {
        let job = json!({"enabled":true,"next_run_at":"2026-01-01T00:00:00+00:00"});
        let at = parse_aware(text(&job, "next_run_at")).unwrap();
        in_profile(|home| {
            assert!(doctor_issues_for_job(home, &job, at + 900.0).is_empty());
            assert_eq!(doctor_issues_for_job(home, &job, at + 901.0).len(), 1);
        });
        assert_eq!(format_lateness(90060.0), "1d 1h");
    }
}
