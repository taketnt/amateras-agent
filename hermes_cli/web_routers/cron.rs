use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new("GET", "/api/cron/jobs", "list_cron_jobs")
        .router("cron")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/cron/jobs/{job_id}", "get_cron_job")
        .router("cron")
        .params(&[
            Param::new("job_id", Kind::Str, true),
            Param::new("profile", Kind::Str, false),
        ]),
    Route::new("GET", "/api/cron/jobs/{job_id}/runs", "list_cron_job_runs")
        .router("cron")
        .params(&[
            Param::new("job_id", Kind::Str, true),
            Param::new("profile", Kind::Str, false),
            Param::new("limit", Kind::Int, false).fallback("20"),
        ]),
    Route::new("POST", "/api/cron/jobs", "create_cron_job")
        .router("cron")
        .body("CronJobCreate", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "GET",
        "/api/cron/jobs/paused/{draft_id}",
        "paused_cron_target",
    )
    .router("cron")
    .params(&[
        Param::new("draft_id", Kind::Uuid, true),
        Param::new("profile", Kind::Str, true),
    ]),
    Route::new(
        "POST",
        "/api/cron/jobs/paused/{draft_id}",
        "create_paused_cron_job",
    )
    .router("cron")
    .body("CronJobCreate", true)
    .params(&[
        Param::new("draft_id", Kind::Uuid, true),
        Param::new("profile", Kind::Str, true),
        Param::new("expected_profile", Kind::Str, false),
        Param::new("expected_install", Kind::Str, false),
    ]),
    Route::new(
        "GET",
        "/api/cron/delivery-targets",
        "get_cron_delivery_targets",
    )
    .router("cron")
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("PUT", "/api/cron/jobs/{job_id}", "update_cron_job")
        .router("cron")
        .body("CronJobUpdate", true)
        .params(&[
            Param::new("job_id", Kind::Str, true),
            Param::new("profile", Kind::Str, false),
        ]),
    Route::new("POST", "/api/cron/jobs/{job_id}/pause", "pause_cron_job")
        .router("cron")
        .params(&[
            Param::new("job_id", Kind::Str, true),
            Param::new("profile", Kind::Str, false),
        ]),
    Route::new("POST", "/api/cron/jobs/{job_id}/resume", "resume_cron_job")
        .router("cron")
        .params(&[
            Param::new("job_id", Kind::Str, true),
            Param::new("profile", Kind::Str, false),
        ]),
    Route::new(
        "POST",
        "/api/cron/jobs/{job_id}/trigger",
        "trigger_cron_job",
    )
    .router("cron")
    .params(&[
        Param::new("job_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new("POST", "/api/cron/jobs/{job_id}/cancel", "cancel_cron_job")
        .router("cron")
        .params(&[
            Param::new("job_id", Kind::Str, true),
            Param::new("profile", Kind::Str, false),
        ]),
    Route::new("DELETE", "/api/cron/jobs/{job_id}", "delete_cron_job")
        .router("cron")
        .params(&[
            Param::new("job_id", Kind::Str, true),
            Param::new("profile", Kind::Str, false),
            Param::new("undo_session", Kind::Str, false),
        ]),
    Route::new("POST", "/api/cron/fire", "cron_fire_webhook").router("cron"),
    Route::new("GET", "/api/cron/blueprints", "list_cron_blueprints")
        .router("cron")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "POST",
        "/api/cron/blueprints/instantiate",
        "instantiate_blueprint",
    )
    .router("cron")
    .body("AutomationBlueprintInstantiate", true)
    .params(&[Param::new("profile", Kind::Str, false)]),
];

pub fn matches_labels_with_reason(value: &str) -> bool {
    matches!(value, "FAILED" | "CANCELLED" | "MISSED")
}

pub const ORDERED_OUTCOME_STATES: &[&str] = &["completed", "failed", "cancelled", "missed"];

crate::native::inputs::fields! {
    Body {
        fire_at,
    }
}

pub const OWNERSHIP_CLAIM_GRACE_SECONDS: f64 = 5.0;
pub const SESSION_DOC_MATCH_SECONDS: f64 = 300.0;
pub const CRON_FIRE_RETRY_AFTER_SECONDS: usize = 60;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Existing {
        is_default_profile,
        name,
    }
}

crate::native::inputs::required! {
    Attempt {
        claimed_at,
        error,
        finished_at,
        id,
        status,
    }
    Doc {
        title,
    }
    Job {
        id,
    }
    Normalized {
        base_url,
        context_from,
        deliver,
        enabled_toolsets,
        failure_deliver,
    }
    Session {
        cron_execution_id,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Normalized {
        base_url ["base_url"],
        context_from ["context_from"],
        deliver ["deliver"],
        enabled_toolsets ["enabled_toolsets"],
        failure_deliver ["failure_deliver"],
    }
    Updates {
        context_from ["context_from"],
        skill ["skill"],
        skills ["skills"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Job {
        id_or_job_id ["id", "job_id"],
    }
    Session {
        ended_at_or_last_active ["ended_at", "last_active"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Attempt {
        delivery_outcome,
    }
    Doc {
        started_at || 0,
    }
    Entry {
        fields => [],
    }
    Inflight {
        claimed_at,
        id,
    }
    Item {
        name || "",
    }
    Job {
        enabled => true,
        id,
        is_default_profile,
        job_id,
        last_error || "",
        last_run_at,
        last_status || "",
        state,
    }
    Refreshed {
        last_run_at,
    }
    Row {
        name,
        status || "",
    }
    Session {
        cron_execution_id,
        cron_job_id,
        ended_at,
        id,
        last_active,
        source,
        started_at || 0,
        title || "",
    }
    Updates {
        context_from,
    }
}

crate::native::inputs::edits! {
    Spec {
        pop_origin remove ["origin"] => null,
    }
}

crate::native::inputs::assign! {
    Effective {
        set_skill ["skill"] => null,
    }
    Entry {
        set_prefill ["prefill"],
    }
    Normalized {
        set_base_url ["base_url"],
        set_context_from ["context_from"],
        set_deliver ["deliver"],
        set_enabled_toolsets ["enabled_toolsets"],
        set_failure_deliver ["failure_deliver"],
    }
    Outcome {
        set_delivery_outcome ["delivery_outcome"],
    }
    Row {
        set_title ["title"],
    }
}

crate::native::inputs::checks! {
    Job {
        state_is_paused ["state"] eq => "paused",
    }
    Session {
        ended_at_is_not_null ["ended_at"] ne => null,
        has_cron_execution_id ["cron_execution_id"] truthy,
        source_is_not_cron ["source"] ne => "cron",
    }
}

crate::native::inputs::normalized! {
    Job {
        last_error_strip ["last_error"] trim true true => "",
        last_status_strip ["last_status"] trim true true => "",
    }
    Row {
        error_strip ["error"] trim true true => "",
    }
}

use crate::{
    cron::{
        executions::Ledger,
        jobs::CronStore,
        jobs_time::{oneshot_instant, parse_iso},
    },
    hermes_cli::{
        dashboard_auth::base::Source,
        web_deps::{Host, Invocation},
        web_server_sessions::{History, Response, Storage},
    },
    persistence::sqlite::{
        _state::keys::{cron_request_range, CRON_PRINCIPAL_ID},
        conversation::_store::portability::cron_run_identity,
    },
};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    io::Read,
    time::UNIX_EPOCH,
};

fn string<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or_default()
}
fn epoch(v: &Value) -> Option<f64> {
    v.as_f64().or_else(|| parse_iso(v.as_str()?.trim()))
}
fn started(row: &Value) -> f64 {
    epoch(&row["started_at"]).unwrap_or_default()
}
fn newest(rows: &mut [Value]) {
    rows.sort_by(|a, b| started(b).total_cmp(&started(a)))
}
fn terminal(row: &Value) -> bool {
    ORDERED_OUTCOME_STATES.contains(&string(row, "status"))
}
fn title(row: &Value, fallback: &str) -> String {
    let label = string(row, "status").replace('_', " ").to_uppercase();
    if label.is_empty() || label == "UNKNOWN" {
        return fallback.into();
    }
    let error = string(row, "error").trim();
    let reason = if matches_labels_with_reason(&label) && !error.is_empty() {
        error
    } else {
        fallback
    };
    format!("{label} · {reason}")
}
fn output(id: String, ts: f64, title: &str, preview: &str) -> Value {
    json!({"id":id,"title":title,"preview":(!preview.is_empty()).then_some(preview),"source":"cron_output",
        "started_at":ts,"ended_at":ts,"last_active":ts,"input_tokens":0,"output_tokens":0,"message_count":0,
        "tool_call_count":0,"model":null,"cwd":null,"archived":false,"is_active":false})
}
fn matches_session(ts: f64, row: &Value) -> bool {
    let end = epoch(&row["ended_at"])
        .or_else(|| epoch(&row["last_active"]))
        .unwrap_or_else(|| started(row));
    ts >= started(row) - SESSION_DOC_MATCH_SECONDS && ts <= end + SESSION_DOC_MATCH_SECONDS
}
pub fn scheduler_owned(session: &Value, live: Option<&Value>) -> bool {
    let Some(live) = live.filter(|_| session["ended_at"].is_null()) else {
        return false;
    };
    let execution = string(session, "cron_execution_id");
    if !execution.is_empty() {
        return execution == string(live, "id");
    }
    epoch(&live["claimed_at"])
        .is_some_and(|claim| started(session) >= claim - OWNERSHIP_CLAIM_GRACE_SECONDS)
}

/// Reconcile within a single job and profile. Sessions carry navigation
/// and usage. A timestamp can suppress a duplicate but cannot assign a
/// terminal verdict to a legacy session.
pub fn reconcile(
    job: &str,
    mut sessions: Vec<Value>,
    mut docs: Vec<Value>,
    attempts: &[Value],
    limit: usize,
) -> Vec<Value> {
    let terminal: Vec<_> = attempts
        .iter()
        .enumerate()
        .filter(|(_, a)| terminal(a))
        .collect();
    let by_id: HashMap<_, _> = terminal
        .iter()
        .filter_map(|(_, a)| {
            let key = string(a, "id");
            (!key.is_empty()).then_some((key, *a))
        })
        .collect();
    for s in &mut sessions {
        if let Some(a) = by_id.get(string(s, "cron_execution_id")) {
            let mut outcome = json!({"status":a["status"]});
            if !string(a, "delivery_outcome").is_empty() {
                outcome["delivery_outcome"] = a["delivery_outcome"].clone()
            }
            s["execution_outcome"] = outcome;
            if a["status"] == "cancelled" {
                s["title"] = title(a, string(s, "title")).into()
            }
        }
    }

    let mut paired = HashSet::new();
    let mut extra = Vec::new();
    let named: HashMap<_, _> = sessions
        .iter()
        .filter_map(|s| {
            let key = string(s, "cron_execution_id");
            (!key.is_empty()).then_some((key, s))
        })
        .collect();
    let legacy = |ts| {
        sessions
            .iter()
            .any(|s| string(s, "cron_execution_id").is_empty() && matches_session(ts, s))
    };
    newest(&mut docs);
    for mut doc in docs {
        let ts = started(&doc);
        let candidates = terminal.iter().copied().filter(|(i, a)| {
            !paired.contains(i)
                && ts + 0.001 >= epoch(&a["claimed_at"]).unwrap_or_default().floor()
                && epoch(&a["finished_at"]).is_none_or(|end| ts <= end + SESSION_DOC_MATCH_SECONDS)
        });
        let rank = |a: &Value| {
            (
                epoch(&a["finished_at"]).is_some_and(|end| ts > end),
                !named
                    .get(string(a, "id"))
                    .is_some_and(|s| matches_session(ts, s)),
            )
        };
        let Some((index, attempt)) = candidates.min_by(|(_, a), (_, b)| {
            rank(a).cmp(&rank(b)).then_with(|| {
                epoch(&b["claimed_at"])
                    .unwrap_or_default()
                    .total_cmp(&epoch(&a["claimed_at"]).unwrap_or_default())
            })
        }) else {
            if !sessions.iter().any(|s| matches_session(ts, s)) {
                extra.push(doc)
            }
            continue;
        };
        paired.insert(index);
        if named.contains_key(string(attempt, "id")) || legacy(ts) {
            continue;
        }
        doc["title"] = title(attempt, string(&doc, "title")).into();
        extra.push(doc)
    }
    for (index, a) in terminal {
        if paired.contains(&index) || named.contains_key(string(a, "id")) {
            continue;
        }
        let ts = epoch(&a["finished_at"])
            .or_else(|| epoch(&a["claimed_at"]))
            .unwrap_or_default();
        if !legacy(ts) {
            extra.push(output(
                format!("cron_output:{job}:exec:{index}"),
                ts,
                &title(a, "Script-only run"),
                string(a, "error").trim(),
            ))
        }
    }
    sessions.extend(extra);
    newest(&mut sessions);
    sessions.truncate(limit);
    sessions
}

pub fn output_preview(raw: &str) -> String {
    let text = raw
        .trim_start_matches('\u{feff}')
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if text.chars().count() <= 180 {
        return text;
    }
    format!("{}…", text.chars().take(179).collect::<String>().trim_end())
}
fn file_time(stem: &str, zone: Option<&str>) -> Option<f64> {
    if stem.len() != 19 || !stem.is_ascii() || stem.as_bytes()[10] != b'_' {
        return None;
    }
    let (date, time) = stem.split_once('_')?;
    oneshot_instant(&format!("{date}T{}", time.replace('-', ":")), zone)
}

pub struct CronProfile<'a> {
    pub jobs: &'a CronStore,
    pub sessions: Option<&'a Connection>,
    pub executions: Option<&'a Ledger>,
    /// Native output names use UTC. Set this for imported wall-clock names.
    pub output_timezone: Option<&'a str>,
}
impl<'a> CronProfile<'a> {
    pub fn new(jobs: &'a CronStore) -> Self {
        Self {
            jobs,
            sessions: None,
            executions: None,
            output_timezone: Some("UTC"),
        }
    }
    fn outputs(&self, job: &Value, limit: usize, attempts: &[Value]) -> Vec<Value> {
        let id = string(job, "id");
        let mut paths = self.jobs.output_files(id);
        paths.sort_unstable_by(|a, b| b.cmp(a));
        let mut docs = Vec::new();
        for path in paths.into_iter().take(limit) {
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let ts = file_time(stem, self.output_timezone)
                .or_else(|| {
                    Some(
                        path.metadata()
                            .ok()?
                            .modified()
                            .ok()?
                            .duration_since(UNIX_EPOCH)
                            .ok()?
                            .as_secs_f64(),
                    )
                })
                .unwrap_or_default();
            let mut bytes = vec![];
            if let Ok(file) = fs::File::open(&path) {
                let _ = file.take(65536).read_to_end(&mut bytes);
            }
            let preview = output_preview(&String::from_utf8_lossy(&bytes));
            let label = if preview.is_empty() {
                "Script-only run"
            } else {
                &preview
            };
            docs.push(output(
                format!("cron_output:{id}:{stem}"),
                ts,
                label,
                &preview,
            ));
        }
        if docs.is_empty() && !attempts.iter().any(terminal) {
            if let Some(ts) = epoch(&job["last_run_at"]) {
                let mut label = string(job, "last_status")
                    .trim()
                    .replace('_', " ")
                    .to_uppercase();
                if label.is_empty() {
                    label = "Script-only run".into()
                }
                let error = string(job, "last_error").trim();
                if !error.is_empty() {
                    label.push_str(" · ");
                    label.push_str(error)
                }
                docs.push(output(
                    format!("cron_output:{id}:latest"),
                    ts,
                    &label,
                    error,
                ))
            }
        }
        docs
    }
    fn sessions(
        &self,
        owner: &str,
        job: &str,
        now: f64,
        limit: usize,
        live: Option<&Value>,
    ) -> Result<Vec<Value>, u16> {
        let Some(db) = self.sessions else {
            return Ok(vec![]);
        };
        let tx = db.unchecked_transaction().available()?;
        let history = History {
            db: &tx,
            profile: owner,
            now,
        };
        let admission=tx.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='session_admissions')",[],|r|r.get::<_,bool>(0)).available()?;
        let legacy = format!("cron_{job}_");
        let (lo, hi) = cron_request_range(job);
        let mut sql = String::from(
            "SELECT id FROM sessions WHERE source='cron' AND hidden=0 AND archived IN (0,1)
            AND (profile_name IS NULL OR profile_name=?1) AND ((id>=?2 AND id<?3)",
        );
        if admission {
            sql.push_str(" OR id IN (SELECT target_session_id FROM session_admissions WHERE principal_id=?4 AND request_id>=?5 AND request_id<?6)")
        }
        sql.push_str(") ORDER BY started_at DESC,id DESC");
        let mut result = vec![];
        {
            let mut query = tx.prepare(&sql).available()?;
            let upper = crate::persistence::sqlite::_state::keys::prefix_range(&legacy)
                .ok_or(400u16)?
                .1;
            let mut rows = if admission {
                query.query(params![owner, legacy, upper, CRON_PRINCIPAL_ID, lo, hi])
            } else {
                query.query(params![owner, legacy, upper])
            }
            .available()?;
            while result.len() < limit {
                let Some(row) = rows.next().available()? else {
                    break;
                };
                let id: String = row.get(0).available()?;
                let Some(identity) = cron_run_identity(&tx, &id)
                    .available()?
                    .filter(|v| v["cron_job_id"] == job)
                else {
                    continue;
                };
                let Some(mut s) = history.metadata(Some(&id))?.pop() else {
                    continue;
                };
                history.decorate(&mut s, false)?;
                s["cron_job_id"] = job.into();
                s["cron_execution_id"] = identity["cron_execution_id"].clone();
                s["profile"] = owner.into();
                s["archived"] = (s["archived"] == 1 || s["archived"] == true).into();
                s["scheduler_owned"] = scheduler_owned(&s, live).into();
                let active = s["ended_at"].is_null()
                    && now - epoch(&s["last_active"]).unwrap_or_else(|| started(&s)) < 300.;
                s["is_active"] = active.into();
                if !active {
                    s["turn_started_at"] = Value::Null
                }
                result.push(s)
            }
        }
        tx.commit().available()?;
        Ok(result)
    }
    fn runs(&self, owner: &str, job: &Value, now: f64, limit: usize) -> Response {
        let id = string(job, "id");
        let mut attempts = vec![];
        let mut live = None;
        if let Some(ledger) = self.executions {
            for a in ledger.list_executions(Some(id), 100, None).available()? {
                if ORDERED_OUTCOME_STATES.contains(&a.status.as_str()) || a.status == "unknown" {
                    attempts.push(json!({"id":a.id,"claimed_at":a.claimed_at,"finished_at":a.finished_at,"error":a.error,"status":a.status,"delivery_outcome":a.delivery_outcome}))
                }
            }
            live = ledger
                .live_inflight_execution(id)
                .available()?
                .map(|a| json!({"id":a.id,"claimed_at":a.claimed_at}));
        }
        let sessions = self.sessions(owner, id, now, limit, live.as_ref())?;
        let docs = self.outputs(job, limit, &attempts);
        Ok(json!({"runs":reconcile(id,sessions,docs,&attempts,limit),"limit":limit}))
    }
}

/// The host supplies only profiles granted to the current principal.
pub struct CronHistory<'a> {
    pub profiles: BTreeMap<String, CronProfile<'a>>,
    pub now: f64,
}
fn stamp(mut job: Value, profile: &str) -> Value {
    job["profile"] = profile.into();
    job["is_default_profile"] = (profile == "default").into();
    job
}
impl CronHistory<'_> {
    fn list(&self, selected: Option<&str>) -> Response {
        let mut jobs = vec![];
        let mut unkeyed = vec![];
        let mut positions = HashMap::new();
        for (name, p) in &self.profiles {
            if selected.is_some_and(|s| s != name) {
                continue;
            }
            let rows = match p.jobs.snapshot() {
                Ok(v) => v,
                Err(_) if selected.is_none() => continue,
                Err(_) => return Err(503),
            };
            for job in rows {
                let row = stamp(job, name);
                let id = string(&row, "id");
                if selected.is_some() {
                    jobs.push(row)
                } else if id.is_empty() || id == "unknown" {
                    unkeyed.push(row)
                } else if let Some(&pos) = positions.get(id) {
                    if name == "default" {
                        jobs[pos] = row
                    }
                } else {
                    positions.insert(id.to_string(), jobs.len());
                    jobs.push(row)
                }
            }
        }
        jobs.extend(unkeyed);
        Ok(jobs.into())
    }
    fn resolve(
        &self,
        hint: Option<&str>,
        restricted: bool,
        key: &str,
    ) -> Result<(&str, &CronProfile<'_>, Value), u16> {
        let mut candidates: Vec<_> = self
            .profiles
            .iter()
            .filter(|(name, _)| !restricted || Some(name.as_str()) == hint)
            .collect();
        candidates
            .sort_by_key(|(name, _)| (Some(name.as_str()) != hint, name.as_str() != "default"));
        for (name, p) in candidates {
            let rows = match p.jobs.snapshot() {
                Ok(v) => v,
                Err(_) if !restricted && hint != Some(name.as_str()) => continue,
                Err(_) => return Err(503),
            };
            let found = if let Some(row) = rows.iter().find(|j| j["id"] == key) {
                Some(row)
            } else {
                let mut matching = rows
                    .iter()
                    .filter(|j| string(j, "name").to_lowercase() == key.to_lowercase());
                let first = matching.next();
                if matching.next().is_some() {
                    return Err(409);
                }
                first
            };
            if let Some(row) = found.filter(|v| !matches!(string(v, "id"), "" | "unknown")) {
                return Ok((name, p, stamp(row.clone(), name)));
            }
        }
        Err(404)
    }
    fn permitted(&self, call: &Invocation<'_>) -> bool {
        call.principal.is_some_and(|p| {
            p.valid()
                && matches!(p.source, Source::Native | Source::Session | Source::Bearer)
                && p.profile.as_deref().is_none_or(|own| {
                    !own.eq_ignore_ascii_case("all")
                        && self.profiles.contains_key(own)
                        && call.request.query.get("profile").is_none_or(|s| s == own)
                })
        })
    }
}
impl Host for CronHistory<'_> {
    fn authorize(&self, call: &Invocation<'_>) -> bool {
        call.request.route.method == "GET"
            && matches!(
                call.request.route.operation,
                "list_cron_jobs" | "get_cron_job" | "list_cron_job_runs"
            )
            && self.permitted(call)
    }
    fn invoke(&self, call: Invocation<'_>) -> Response {
        if !self.authorize(&call) {
            return Err(403);
        }
        let args = call.arguments()?;
        let own = call.principal.and_then(|p| p.profile.as_deref());
        let selected = own.or_else(|| {
            args["profile"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("all"))
        });
        let op = call.request.route.operation;
        if op == "list_cron_jobs" {
            return self.list(selected);
        }
        let (owner, profile, job) =
            self.resolve(selected, own.is_some(), string(&args, "job_id"))?;
        if op == "get_cron_job" {
            return Ok(job);
        }
        if !self.now.is_finite() {
            return Err(503);
        }
        profile.runs(
            owner,
            &job,
            self.now,
            args["limit"].as_i64().unwrap_or(20).clamp(1, 100) as usize,
        )
    }
}

use crate::{
    cron::{job_definition::JobStore, session_notes::add_session_note},
    hermes_cli::web_server_cron::{dashboard_fields, DashboardPolicy},
};

/// Bind the mutation capability separately from read access.
pub struct CronDashboard<'a, P> {
    pub history: CronHistory<'a>,
    pub writable: bool,
    pub default_profile: &'a str,
    pub policy: &'a P,
}
impl<P: DashboardPolicy> CronDashboard<'_, P> {
    fn write_profile<'a>(
        &'a self,
        call: &'a Invocation<'_>,
        args: &'a Value,
    ) -> Result<&'a str, u16> {
        let profile = call
            .principal
            .and_then(|p| p.profile.as_deref())
            .or_else(|| args["profile"].as_str())
            .unwrap_or(self.default_profile);
        if profile.trim().is_empty() || profile.eq_ignore_ascii_case("all") {
            return Err(400);
        }
        if !self.history.profiles.contains_key(profile) {
            return Err(404);
        }
        Ok(profile)
    }
    fn trigger(&self, owner: &str, store: &CronStore, mut job: Value) -> Response {
        let force = job["enabled"] == false || job["state"] == "paused";
        let ran = self.policy.fire(owner, &job, force)?;
        let current = store.get_job(string(&job, "id")).map_err(|_| 503u16)?;
        if !ran
            && current
                .as_ref()
                .is_none_or(|j| j["last_run_at"] == job["last_run_at"])
        {
            return Err(409);
        }
        if let Some(row) = current {
            return Ok(row);
        }
        job["enabled"] = false.into();
        job["state"] = "completed".into();
        Ok(job)
    }
    fn mutate(&self, call: &Invocation<'_>) -> Response {
        let args = call.arguments()?;
        let op = call.request.route.operation;
        if op == "create_cron_job" {
            let owner = self.write_profile(call, &args)?;
            let store = self.history.profiles[owner].jobs;
            let guard = store.lock_jobs(None).map_err(|_| 503u16)?;
            let fields =
                dashboard_fields(store, owner, self.policy, None, call.json.ok_or(422u16)?)?;
            let result = store.create_job(&fields).map_err(|_| {
                if store.snapshot().is_err() {
                    503u16
                } else {
                    400u16
                }
            })?;
            drop(guard);
            self.policy.changed(owner);
            return Ok(result);
        }
        let hint = call
            .principal
            .and_then(|p| p.profile.as_deref())
            .or_else(|| args["profile"].as_str());
        if hint.is_some_and(|s| s.trim().is_empty() || s.eq_ignore_ascii_case("all")) {
            return Err(400);
        }
        let (owner, profile, row) =
            self.history
                .resolve(hint, hint.is_some(), string(&args, "job_id"))?;
        let store = profile.jobs;
        let id = string(&row, "id");
        let guard = store.lock_jobs(Some(id)).map_err(|_| 503u16)?;
        let current = store
            .snapshot()
            .map_err(|_| 503u16)?
            .into_iter()
            .find(|j| j["id"] == id)
            .ok_or(404u16)?;
        if stamp(current.clone(), owner) != row {
            return Err(409);
        }
        let result = match op {
            "update_cron_job" => {
                let fields = dashboard_fields(
                    store,
                    owner,
                    self.policy,
                    Some(&current),
                    &call.json.ok_or(422u16)?["updates"],
                )?;
                store
                    .update_job(id, &fields)
                    .map_err(|_| 400u16)?
                    .ok_or(404u16)?
            }
            "pause_cron_job" => store
                .pause_job(id, None, false)
                .map_err(|_| 409u16)?
                .ok_or(404u16)?,
            "resume_cron_job" => store.resume_job(id).map_err(|_| 409u16)?.ok_or(404u16)?,
            "trigger_cron_job" => {
                drop(guard);
                return self.trigger(owner, store, current);
            }
            "cancel_cron_job" => {
                let mut v = store
                    .cancel_job_run(id, Some("cancelled on request (Stop)"))
                    .map_err(|_| 503u16)?;
                v["job_id"] = id.into();
                return Ok(v);
            }
            "delete_cron_job" => {
                if !store.remove_job(id).map_err(|_| 400u16)? {
                    return Err(404);
                }
                if let Some(session) = args["undo_session"].as_str().filter(|s| !s.is_empty()) {
                    let name = current["name"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .unwrap_or(id);
                    add_session_note(store,session,&format!("[Schedule] The user removed \"{name}\" with Undo; it is no longer scheduled.")).map_err(|_|503u16)?;
                }
                json!({"ok":true})
            }
            _ => return Err(403),
        };
        drop(guard);
        self.policy.changed(owner);
        Ok(result)
    }
}
impl<P: DashboardPolicy> Host for CronDashboard<'_, P> {
    fn authorize(&self, call: &Invocation<'_>) -> bool {
        self.history.authorize(call)
            || self.writable
                && self.history.permitted(call)
                && matches!(
                    (call.request.route.method, call.request.route.operation),
                    (
                        "POST",
                        "create_cron_job"
                            | "pause_cron_job"
                            | "resume_cron_job"
                            | "trigger_cron_job"
                            | "cancel_cron_job"
                    ) | ("PUT", "update_cron_job")
                        | ("DELETE", "delete_cron_job")
                )
    }
    fn invoke(&self, call: Invocation<'_>) -> Response {
        if !self.authorize(&call) {
            return Err(403);
        }
        if self.history.authorize(&call) {
            return self.history.invoke(call);
        }
        self.mutate(&call)
    }
}

use crate::cron::{
    blueprint_catalog::{
        blueprint_catalog_entry, blueprint_prefill, fill_blueprint, get_blueprint, list_blueprints,
    },
    job_definition::{create_paused_draft, DraftError},
};

/// Only display metadata belongs here. Do not expose actual home addresses or credentials.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeliveryTarget {
    pub id: String,
    pub name: String,
    pub home_target_set: bool,
    pub home_env_var: Option<String>,
}
#[derive(Default)]
pub struct CronCatalog {
    /// None means discovery failed. Preserve the blueprint's static options then.
    pub targets: Option<Vec<DeliveryTarget>>,
    /// Already validated plugin declarations from this profile's registry.
    pub plugins: Vec<Value>,
}
impl CronCatalog {
    fn platforms(&self) -> impl Iterator<Item = &DeliveryTarget> {
        let mut seen = HashSet::new();
        self.targets.iter().flatten().filter(move |t| {
            !matches!(t.id.as_str(), "local" | "origin" | "")
                && t.id.trim() == t.id
                && !t.id.contains([',', ':'])
                && !t.id.chars().any(char::is_control)
                && seen.insert(&t.id)
        })
    }
    pub fn delivery_targets(&self) -> Value {
        let mut targets = vec![
            json!({"id":"local","name":"Local (save only)","home_target_set":true,"home_env_var":null}),
        ];
        targets.extend(self.platforms().map(|t|json!({"id":t.id,"name":t.name,"home_target_set":t.home_target_set,"home_env_var":t.home_env_var})));
        json!({"targets":targets})
    }
    pub fn blueprints(&self) -> Value {
        let mut options = vec!["origin", "local"];
        options.extend(self.platforms().map(|t| t.id.as_str()));
        let mut seen = HashSet::new();
        let mut entries = Vec::new();
        for bp in list_blueprints(&self.plugins) {
            let Some(key) = bp["key"].as_str() else {
                continue;
            };
            if !seen.insert(key.to_owned()) || get_blueprint(key, &self.plugins) != Some(&bp) {
                continue;
            }
            let mut entry = blueprint_catalog_entry(&bp);
            entry["prefill"] = json!(blueprint_prefill(&bp));
            if self.targets.is_some() {
                for field in entry["fields"].as_array_mut().into_iter().flatten() {
                    if field["name"] == "deliver" {
                        field["options"] = json!(options)
                    }
                }
            }
            entries.push(entry)
        }
        json!({"blueprints":entries})
    }
    pub fn instantiate(&self, body: &Value) -> Response {
        let key = body["blueprint"].as_str().ok_or(422u16)?;
        let bp = get_blueprint(key, &self.plugins).ok_or(404u16)?;
        let empty = json!({});
        let values = body.get("values").unwrap_or(&empty);
        if !values
            .as_object()
            .is_some_and(|map| map.values().all(|v| !v.is_object() && !v.is_array()))
        {
            return Err(422);
        }
        let mut spec = fill_blueprint(bp, values, None).map_err(|_| 422u16)?;
        spec.as_object_mut().ok_or(422u16)?.remove("origin");
        Ok(spec)
    }
}

/// Bind draft confirmation to the installation serving this request.
pub struct CronRoutines<'a, P> {
    pub dashboard: CronDashboard<'a, P>,
    pub install_id: Option<&'a str>,
    pub catalogs: BTreeMap<String, CronCatalog>,
}
impl<P: DashboardPolicy> CronRoutines<'_, P> {
    fn target(&self, owner: &str) -> Response {
        let id = self
            .install_id
            .filter(|s| {
                s.len() == 32
                    && s.bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            })
            .ok_or(503u16)?;
        Ok(json!({"profile":owner,"install_id":id}))
    }
    fn save(&self, owner: &str, body: &Value, draft: Option<&str>) -> Response {
        let store = self.dashboard.history.profiles[owner].jobs;
        let guard = store.lock_jobs(None).map_err(|_| 503u16)?;
        let fields = dashboard_fields(store, owner, self.dashboard.policy, None, body)?;
        let result = match draft {
            Some(id) => {
                let canonical = id.to_ascii_lowercase();
                let rows = store.snapshot().map_err(|_| 503u16)?;
                let previous = rows.iter().any(|j| j["paused_draft"]["id"] == canonical);
                let job = create_paused_draft(store, &canonical, &fields, Value::to_string)
                    .map_err(|e| match e {
                        DraftError::Conflict(_) => 409u16,
                        DraftError::Invalid(_) | DraftError::Store(_) => 400,
                    })?;
                if previous {
                    return Ok(job);
                }
                job
            }
            None => store.create_job(&fields).map_err(|_| {
                if store.snapshot().is_err() {
                    503u16
                } else {
                    400u16
                }
            })?,
        };
        drop(guard);
        self.dashboard.policy.changed(owner);
        Ok(result)
    }
}
impl<P: DashboardPolicy> Host for CronRoutines<'_, P> {
    fn authorize(&self, call: &Invocation<'_>) -> bool {
        self.dashboard.authorize(call)
            || self.dashboard.history.permitted(call)
                && match (call.request.route.method, call.request.route.operation) {
                    (
                        "GET",
                        "paused_cron_target" | "get_cron_delivery_targets" | "list_cron_blueprints",
                    ) => true,
                    ("POST", "instantiate_blueprint" | "create_paused_cron_job") => {
                        self.dashboard.writable
                    }
                    _ => false,
                }
    }
    fn invoke(&self, call: Invocation<'_>) -> Response {
        if !self.authorize(&call) {
            return Err(403);
        }
        if self.dashboard.authorize(&call) {
            return self.dashboard.invoke(call);
        }
        let args = call.arguments()?;
        let owner = self.dashboard.write_profile(&call, &args)?;
        let fallback = CronCatalog::default();
        let catalog = self.catalogs.get(owner).unwrap_or(&fallback);
        match call.request.route.operation {
            "get_cron_delivery_targets" => Ok(catalog.delivery_targets()),
            "list_cron_blueprints" => Ok(catalog.blueprints()),
            "instantiate_blueprint" => {
                self.save(owner, &catalog.instantiate(call.json.ok_or(422u16)?)?, None)
            }
            "paused_cron_target" => self.target(owner),
            "create_paused_cron_job" => {
                let body = call.json.ok_or(422u16)?;
                if body["paused"] != true {
                    return Err(400);
                }
                if !args["expected_profile"].is_null() || !args["expected_install"].is_null() {
                    let actual = self.target(owner)?;
                    if actual["profile"] != args["expected_profile"]
                        || actual["install_id"] != args["expected_install"]
                    {
                        return Err(409);
                    }
                }
                self.save(owner, body, Some(args["draft_id"].as_str().ok_or(422u16)?))
            }
            _ => Err(403),
        }
    }
}
