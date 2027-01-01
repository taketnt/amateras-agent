//! Read-only suppression policy for Kanban dispatch. Never starts or stops a worker.
use super::{
    kanban_db_schedule::SCHEDULED_WAKE_REASON,
    kanban_worker_log::{read_worker_log_from_offset, worker_log_path},
};
use crate::cron::jobs_time::{parse_aware, utc_iso};
use rusqlite::{params, types::ValueRef, Connection, OptionalExtension, Result, Row};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{path::Path, time::UNIX_EPOCH};

pub const DEFAULT_RATE_LIMIT_COOLDOWN_SECONDS: i64 = 300;
pub const DEFAULT_RATE_LIMIT_MAX_COOLDOWN_SECONDS: i64 = 21600;
pub const DEFAULT_RATE_LIMIT_RESET_MAX_SECONDS: i64 = 1209600;
const COOLDOWN: &str = "rate_limit_cooldown";
pub struct Policy<'a> {
    pub home: &'a Path,
    pub board: Option<&'a str>,
    pub cooldown: i64,
    pub max_cooldown: i64,
    pub reset_max: i64,
    /// Return the route digest only, never raw configuration or credentials.
    pub fingerprint: &'a dyn Fn(&str) -> Option<String>,
    pub reset_instant: &'a dyn Fn(&str, f64) -> Option<f64>,
}
impl<'a> Policy<'a> {
    pub fn new(
        home: &'a Path,
        board: Option<&'a str>,
        env: &Value,
        fingerprint: &'a dyn Fn(&str) -> Option<String>,
        reset_instant: &'a dyn Fn(&str, f64) -> Option<f64>,
    ) -> Self {
        let get = |k: &str, default: i64| {
            env[k]
                .as_i64()
                .or_else(|| env[k].as_str()?.trim().parse().ok())
                .filter(|v| *v >= 0)
                .unwrap_or(default)
        };
        let cooldown = get(
            "AMATERAS_KANBAN_RATE_LIMIT_COOLDOWN_SECONDS",
            DEFAULT_RATE_LIMIT_COOLDOWN_SECONDS,
        );
        Self {
            home,
            board,
            cooldown,
            max_cooldown: get(
                "AMATERAS_KANBAN_RATE_LIMIT_MAX_COOLDOWN_SECONDS",
                DEFAULT_RATE_LIMIT_MAX_COOLDOWN_SECONDS,
            )
            .max(cooldown),
            reset_max: get(
                "AMATERAS_KANBAN_RATE_LIMIT_RESET_MAX_SECONDS",
                DEFAULT_RATE_LIMIT_RESET_MAX_SECONDS,
            ),
            fingerprint,
            reset_instant,
        }
    }
}
fn sorted_json(v: &Value) -> String {
    match v {
        Value::Object(m) => {
            let mut keys: Vec<_> = m.keys().collect();
            keys.sort();
            let parts: Vec<_> = keys
                .into_iter()
                .map(|k| format!("{}: {}", sorted_json(&json!(k)), sorted_json(&m[k])))
                .collect();
            format!("{{{}}}", parts.join(", "))
        }
        Value::Array(a) => format!(
            "[{}]",
            a.iter().map(sorted_json).collect::<Vec<_>>().join(", ")
        ),
        _ => {
            let mut s = String::new();
            for unit in v.to_string().encode_utf16() {
                if unit < 127 {
                    s.push(unit as u8 as char);
                } else {
                    s.push_str(&format!("\\u{unit:04x}"));
                }
            }
            s
        }
    }
}
pub fn agent_route_fingerprint(cfg: &Value) -> String {
    let route = json!({"model":cfg["model"],"fallback_providers":cfg["fallback_providers"],"fallback":cfg["fallback"]});
    format!("{:x}", Sha256::digest(sorted_json(&route).as_bytes()))[..16].to_owned()
}
fn string(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn positive(v: &Value) -> Option<f64> {
    v.as_f64().filter(|n| n.is_finite() && *n > 0.)
}
fn epoch(v: &Value) -> Option<f64> {
    v.as_f64()
        .or_else(|| v.as_str()?.trim().parse().ok())
        .or_else(|| parse_aware(v.as_str()?))
        .filter(|n| n.is_finite())
}
fn row(r: &Row<'_>) -> Result<Value> {
    let mut out = json!({});
    for (i, name) in r.as_ref().column_names().into_iter().enumerate() {
        let value = match r.get_ref(i)? {
            ValueRef::Integer(n) => json!(n),
            ValueRef::Real(n) => json!(n),
            ValueRef::Null => Value::Null,
            ValueRef::Text(v) | ValueRef::Blob(v) => json!(String::from_utf8_lossy(v)),
        };
        out[name] = if matches!(name, "metadata" | "payload") {
            serde_json::from_str::<Value>(string(&value))
                .ok()
                .filter(Value::is_object)
                .unwrap_or_else(|| json!({}))
        } else {
            value
        };
    }
    Ok(out)
}
fn event(db: &Connection, task: &str, run: i64, kind: &str) -> Result<Value> {
    Ok(db.query_row("SELECT created_at,payload FROM task_events WHERE task_id=? AND run_id=? AND kind=? ORDER BY id DESC LIMIT 1",
        params![task,run,kind],row).optional()?.unwrap_or_default())
}
fn latest_runs(db: &Connection, task: &str) -> Result<Vec<Value>> {
    let mut q=db.prepare("SELECT id,profile,outcome,started_at,ended_at,metadata,error FROM task_runs WHERE task_id=? AND ended_at IS NOT NULL ORDER BY ended_at DESC,id DESC LIMIT 12")?;
    let rows = q.query_map([task], row)?;
    rows.collect()
}
fn current_run(db: &Connection, task: &str) -> Result<Option<i64>> {
    db.query_row("SELECT COALESCE(current_run_id,(SELECT id FROM task_runs WHERE task_id=?1 AND ended_at IS NOT NULL ORDER BY ended_at DESC,id DESC LIMIT 1)) FROM tasks WHERE id=?1",[task],|r|r.get(0)).optional().map(Option::flatten)
}
fn quota_reason(reason: &str) -> bool {
    matches!(
        reason.trim(),
        "rate_limit" | "upstream_rate_limit" | "billing"
    )
}
fn has(text: &str, patterns: &[&str]) -> bool {
    let t = text.to_lowercase();
    let word = |c: char| c.is_alphanumeric() || c == '_';
    for (i, c) in t.char_indices() {
        if !word(c) || t[..i].chars().next_back().is_some_and(word) {
            continue;
        }
        'pattern: for pat in patterns {
            let mut rem = &t[i..];
            for p in pat.chars() {
                match p {
                    '~' => {
                        if rem.starts_with(|x: char| x.is_whitespace() || matches!(x, '_' | '-')) {
                            rem = &rem[rem.chars().next().unwrap().len_utf8()..];
                        }
                    }
                    '+' => {
                        if !rem.starts_with(char::is_whitespace) {
                            continue 'pattern;
                        }
                        rem = rem.trim_start();
                    }
                    ' ' => {
                        let Some(tail) = rem.strip_prefix(|x: char| x.is_whitespace() || x == '_')
                        else {
                            continue 'pattern;
                        };
                        rem = tail;
                    }
                    _ => {
                        let Some(tail) = rem.strip_prefix(p) else {
                            continue 'pattern;
                        };
                        rem = tail;
                    }
                }
            }
            if !rem.starts_with(word) {
                return true;
            }
        }
    }
    false
}
pub fn is_temporary_failure(reason: &str, text: &str) -> bool {
    if !reason.trim().is_empty() {
        return !quota_reason(reason);
    }
    has(
        text,
        &[
            "500",
            "502",
            "503",
            "504",
            "529",
            "overloaded",
            "server~error",
            "service~unavailable",
            "bad~gateway",
            "time~out",
            "timed~out",
            "temporarily~unavailable",
        ],
    ) && !has(
        text,
        &[
            "rate~limit",
            "429",
            "402",
            "quota",
            "billing",
            "usage~limit",
            "usage~window",
            "daily~limit",
            "weekly~limit",
            "credit+exhausted",
            "credits+exhausted",
            "too+many+requests",
        ],
    )
}
fn blocker(text: &str) -> bool {
    has(
        text,
        &[
            "quota",
            "rate~limit",
            "429",
            "403",
            "auth",
            "authenticate",
            "authenticates",
            "authenticated",
            "authenticating",
            "authentication",
            "authorize",
            "authorizes",
            "authorized",
            "authorizing",
            "authorization",
            "authorise",
            "authorises",
            "authorised",
            "authorising",
            "authorisation",
            "authz",
            "unauthorized",
            "forbidden",
            "billing",
            "subscription",
            "access denied",
            "permission denied",
            "invalid api key",
        ],
    )
}
fn pr_url(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    ["https://github.com/", "http://github.com/"]
        .iter()
        .any(|prefix| {
            lower.match_indices(*prefix).any(|(i, _)| {
                let mut parts = lower[i + prefix.len()..].split('/');
                (0..2).all(|_| {
                    parts
                        .next()
                        .is_some_and(|s| !s.is_empty() && !s.contains(char::is_whitespace))
                }) && parts.next() == Some("pull")
                    && parts
                        .next()
                        .is_some_and(|s| s.starts_with(|c: char| c.is_ascii_digit()))
            })
        })
}
fn attempt_log(
    db: &Connection,
    task: &str,
    id: i64,
    started: Option<f64>,
    policy: &Policy<'_>,
) -> Result<String> {
    let spawned = event(db, task, id, "spawned")?;
    if let Some(offset) = spawned["payload"]["log_offset"]
        .as_i64()
        .filter(|v| *v >= 0)
    {
        return Ok(read_worker_log_from_offset(
            policy.home,
            task,
            offset,
            4000,
            policy.board,
        ));
    }
    let modified = worker_log_path(policy.home, task, policy.board)
        .ok()
        .and_then(|p| {
            p.metadata()
                .ok()?
                .modified()
                .ok()?
                .duration_since(UNIX_EPOCH)
                .ok()
        })
        .map(|d| d.as_secs_f64());
    if !modified.zip(started).is_some_and(|(m, s)| m >= s) {
        return Ok(String::new());
    }
    Ok(read_worker_log_from_offset(
        policy.home,
        task,
        0,
        4000,
        policy.board,
    ))
}
pub fn inspect_rate_limit_evidence(
    db: &Connection,
    task: &str,
    run: Option<i64>,
    now: f64,
    p: &Policy<'_>,
) -> Result<(Option<f64>, bool)> {
    let id = match run {
        Some(id) => id,
        None => match current_run(db, task)? {
            Some(id) => id,
            None => return Ok((None, false)),
        },
    };
    let record = db
        .query_row(
            "SELECT started_at,ended_at FROM task_runs WHERE task_id=? AND id=?",
            params![task, id],
            row,
        )
        .optional()?
        .unwrap_or_default();
    let result = event(db, task, id, "worker_result")?;
    let payload = &result["payload"];
    let anchor = [epoch(&record["ended_at"]), epoch(&result["created_at"])]
        .into_iter()
        .flatten()
        .reduce(f64::min)
        .unwrap_or(now);
    let reason = string(&payload["failure_reason"]);
    if is_temporary_failure(reason, "") {
        return Ok((None, true));
    }
    for key in ["failure_resets_at", "resets_at", "quota_resets_at"] {
        if let Some(n) = positive(&payload[key]) {
            return Ok((
                (n <= now || n - anchor <= p.reset_max as f64).then_some(n),
                false,
            ));
        }
    }
    let output = if result.is_null() {
        attempt_log(db, task, id, epoch(&record["started_at"]), p)?
    } else {
        string(&payload["last_output"]).to_owned()
    };
    if is_temporary_failure(reason, &output) {
        return Ok((None, true));
    }
    Ok((
        (p.reset_instant)(&output, anchor)
            .filter(|t| *t > anchor && *t - anchor <= p.reset_max as f64),
        false,
    ))
}
fn first<'a>(values: &[&'a Value]) -> &'a Value {
    values
        .iter()
        .copied()
        .find(|v| !string(v).is_empty())
        .unwrap_or(&Value::Null)
}
fn route_key(run: &Value) -> Value {
    let m = &run["metadata"];
    json!([
        first(&[&m["rate_limit_agent"], &run["profile"]]),
        first(&[
            &m["rate_limit_provider_override"],
            &m["rate_limit_provider"]
        ]),
        first(&[&m["rate_limit_model_override"], &m["rate_limit_model"]])
    ])
}
pub fn record_rate_limit_reset(
    db: &Connection,
    task: &str,
    now: f64,
    p: &Policy<'_>,
    payload: &mut Value,
    error: &mut String,
) -> Result<()> {
    let Some(id) = current_run(db, task)? else {
        return Ok(());
    };
    let t = db.query_row(
        "SELECT assignee,provider_override,model_override FROM tasks WHERE id=?",
        [task],
        row,
    )?;
    let run = db
        .query_row(
            "SELECT profile FROM task_runs WHERE task_id=? AND id=?",
            params![task, id],
            row,
        )
        .optional()?
        .unwrap_or_default();
    let wr = event(db, task, id, "worker_result")?;
    let wr = &wr["payload"];
    let cl = event(db, task, id, "claimed")?;
    let cl = &cl["payload"];
    if !payload.is_object() {
        *payload = json!({});
    }
    let agent = first(&[
        &cl["assignee"],
        &run["profile"],
        &wr["agent"],
        &t["assignee"],
    ]);
    if let Some(name) = agent.as_str() {
        payload["rate_limit_agent"] = agent.clone();
        if let Some(fp) = (p.fingerprint)(name) {
            payload["rate_limit_agent_route"] = json!(fp);
        }
    }
    let src = if cl.get("provider_override").is_some() || cl.get("model_override").is_some() {
        cl
    } else {
        &t
    };
    for k in ["model", "provider"] {
        payload[format!("rate_limit_{k}_override")] = src[format!("{k}_override")].clone();
        if !string(&wr[k]).is_empty() {
            payload[format!("rate_limit_{k}")] = wr[k].clone();
        }
    }
    let reason = string(&wr["failure_reason"]).trim();
    if !reason.is_empty() {
        payload["failure_reason"] = json!(reason);
    }
    if let (Some(reset), false) = inspect_rate_limit_evidence(db, task, Some(id), now, p)? {
        payload["quota_resets_at"] = json!(if reset > now {
            reset.ceil() as i64
        } else {
            reset as i64
        });
        if reset > now {
            let stamp = utc_iso(reset.floor());
            if let Some(date) = stamp.strip_suffix("+00:00") {
                error.push_str(&format!(" — provider window reopens at {date}Z"));
            }
        }
    }
    Ok(())
}

fn events_since(db: &Connection, task: &str, since: i64, strict: bool) -> Result<Vec<Value>> {
    let mut q = db.prepare(
        "SELECT kind,payload,created_at FROM task_events WHERE task_id=? AND created_at>=?",
    )?;
    let rows = q.query_map(params![task, since], row)?;
    let mut out = vec![];
    for r in rows {
        let v = r?;
        if epoch(&v["created_at"]).is_some_and(|t| {
            if strict {
                t > since as f64
            } else {
                t >= since as f64
            }
        }) {
            out.push(v);
        }
    }
    Ok(out)
}
fn route_changed(
    db: &Connection,
    task: &str,
    t: &Value,
    run: &Value,
    p: &Policy<'_>,
) -> Result<bool> {
    let m = &run["metadata"];
    let id = run["id"].as_i64().ok_or(rusqlite::Error::InvalidQuery)?;
    let cl = event(db, task, id, "claimed")?;
    let cl = &cl["payload"];
    let agent = first(&[&m["rate_limit_agent"], &cl["assignee"], &run["profile"]]);
    if !agent.is_null() && *agent != t["assignee"] {
        return Ok(true);
    }
    if let Some(old) = m["rate_limit_agent_route"].as_str() {
        if (p.fingerprint)(string(agent)).is_some_and(|s| s != old) {
            return Ok(true);
        }
    }
    let (cp, cm) = (&t["provider_override"], &t["model_override"]);
    if !string(&m["rate_limit_provider"]).is_empty()
        && !string(&m["rate_limit_model"]).is_empty()
        && *cp == m["rate_limit_provider"]
        && *cm == m["rate_limit_model"]
    {
        return Ok(false);
    }
    if m.get("rate_limit_provider_override").is_some()
        || m.get("rate_limit_model_override").is_some()
    {
        return Ok(
            *cp != m["rate_limit_provider_override"] || *cm != m["rate_limit_model_override"]
        );
    }
    if cl.get("provider_override").is_some() || cl.get("model_override").is_some() {
        return Ok(*cp != cl["provider_override"] || *cm != cl["model_override"]);
    }
    if let Some(start) = epoch(&run["started_at"]).or_else(|| epoch(&run["ended_at"])) {
        return Ok(events_since(db, task, start as i64, false)?
            .iter()
            .any(|e| e["kind"] == "model_override_set"));
    }
    Ok(false)
}
fn unblocked(db: &Connection, task: &str, id: i64) -> Result<bool> {
    let mut q = db.prepare(
        "SELECT payload FROM task_events WHERE task_id=?1 AND kind='unblocked' AND id>(
        SELECT MAX(id) FROM task_events WHERE task_id=?1 AND run_id=?2 AND kind='rate_limited')",
    )?;
    for r in q.query_map(params![task, id], row)? {
        if r?["payload"]["reason"] != SCHEDULED_WAKE_REASON {
            return Ok(true);
        }
    }
    Ok(false)
}
fn rate_limit_hold(
    db: &Connection,
    task: &str,
    t: &Value,
    runs: &[Value],
    now: i64,
    p: &Policy<'_>,
) -> Result<Option<&'static str>> {
    let run = &runs[0];
    let Some(ended) = epoch(&run["ended_at"]) else {
        return Ok(None);
    };
    let id = run["id"].as_i64().ok_or(rusqlite::Error::InvalidQuery)?;
    if route_changed(db, task, t, run, p)? || unblocked(db, task, id)? {
        return Ok(None);
    }
    let since = now as f64 - ended;
    let base = (since < p.cooldown as f64).then_some(COOLDOWN);
    let m = &run["metadata"];
    if is_temporary_failure(string(&m["failure_reason"]), "") {
        return Ok(base);
    }
    let reset = if let Some(n) = positive(&m["quota_resets_at"]) {
        Some(n)
    } else {
        let (reset, temporary) = inspect_rate_limit_evidence(db, task, Some(id), now as f64, p)?;
        if temporary {
            return Ok(base);
        }
        reset
    };
    let key = route_key(run);
    let streak = runs
        .iter()
        .take_while(|r| {
            r["outcome"] == "rate_limited"
                && !is_temporary_failure(string(&r["metadata"]["failure_reason"]), "")
                && route_key(r) == key
        })
        .count();
    if let Some(n) = reset {
        if now as f64 >= n {
            return Ok(if streak > 1 { base } else { None });
        }
        if n - now as f64 <= p.reset_max as f64 {
            return Ok(Some(COOLDOWN));
        }
    }
    let mut hold = p.cooldown;
    for _ in 1..streak {
        hold = hold.saturating_mul(2).min(p.max_cooldown.max(p.cooldown));
    }
    Ok((since < hold as f64).then_some(COOLDOWN))
}
fn handoff(event: &Value) -> bool {
    let data = &event["payload"];
    match string(&event["kind"]) {
        "changes_requested" | "review_reopened" => true,
        "assigned" => {
            data["source"] != "kanban.default_assignee"
                && !string(&data["assignee"]).is_empty()
                && data.get("from").is_some()
                && data["from"] != data["assignee"]
        }
        _ => false,
    }
}
pub fn check_respawn_guard(
    db: &Connection,
    task: &str,
    lane: &str,
    now: i64,
    p: &Policy<'_>,
) -> Result<Option<&'static str>> {
    let Some(t)=db.query_row("SELECT assignee,provider_override,model_override,last_failure_error FROM tasks WHERE id=?",[task],row).optional()?else{return Ok(None);};
    let runs = latest_runs(db, task)?;
    let last = runs.first().unwrap_or(&Value::Null);
    let outcome = string(&last["outcome"]);
    let infrastructure = outcome == "spawn_failed" && last["metadata"]["infrastructure"] == true;
    if infrastructure
        && p.cooldown > 0
        && epoch(&last["ended_at"]).is_some_and(|end| now as f64 - end < p.cooldown as f64)
    {
        return Ok(Some("infrastructure_cooldown"));
    }
    if outcome == "rate_limited" {
        if p.cooldown <= 0 {
            return Ok(None);
        }
        return rate_limit_hold(db, task, &t, &runs, now, p);
    }
    if !t["last_failure_error"].is_null() && outcome != "crashed" && !infrastructure {
        let evidence = if !last["error"].is_null() {
            string(&last["error"])
        } else if runs.is_empty() || matches!(outcome, "spawn_failed" | "timed_out" | "gave_up") {
            string(&t["last_failure_error"])
        } else {
            ""
        };
        if blocker(evidence) {
            return Ok(Some("blocker_auth"));
        }
    }
    if lane == "review" {
        return Ok(None);
    }
    let cutoff = now.saturating_sub(3600);
    let mut q = db.prepare(
        "SELECT ended_at FROM task_runs WHERE task_id=? AND outcome='completed' AND ended_at>=?",
    )?;
    let mut success = None;
    for result in q.query_map(params![task, cutoff], row)? {
        if let Some(n) = epoch(&result?["ended_at"]).filter(|v| *v >= cutoff as f64) {
            success = Some(success.map_or(n as i64, |s: i64| s.max(n as i64)));
        }
    }
    if let Some(at) = success {
        if !events_since(db, task, at, false)?.iter().any(|e| {
            matches!(
                string(&e["kind"]),
                "status" | "promoted" | "unblocked" | "reclaimed"
            )
        }) {
            return Ok(Some("recent_success"));
        }
    }
    let cutoff = now.saturating_sub(86400);
    let mut q =
        db.prepare("SELECT created_at,body FROM task_comments WHERE task_id=? AND created_at>=?")?;
    let mut pr = None;
    for result in q.query_map(params![task, cutoff], row)? {
        let r = result?;
        let stamp = epoch(&r["created_at"]).unwrap_or(now as f64) as i64;
        if stamp >= cutoff && pr_url(string(&r["body"])) {
            pr = Some(pr.map_or(stamp, |s: i64| s.max(stamp)));
        }
    }
    if let Some(at) = pr {
        if !events_since(db, task, at, true)?.iter().any(handoff) {
            return Ok(Some("active_pr"));
        }
    }
    Ok(None)
}
pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new(
            "AMATERAS_KANBAN_RATE_LIMIT_MAX_COOLDOWN_SECONDS",
            InputType::Integer,
            None,
        ),
        Input::new(
            "AMATERAS_KANBAN_RATE_LIMIT_RESET_MAX_SECONDS",
            InputType::Integer,
            None,
        ),
    ]
};

pub fn lookup_guard_time_cols(key: &str) -> Option<&'static str> {
    match key {
        "task_runs" => Some("ended_at"),
        "task_events" | "task_comments" => Some("created_at"),
        _ => None,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        assignee,
        source,
    }
}

pub const RESPAWN_GUARD_SUCCESS_WINDOW: usize = 3600;
pub const RESPAWN_GUARD_PR_WINDOW: usize = 86400;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Meta {
        failure_reason,
        quota_resets_at,
        rate_limit_agent,
        rate_limit_agent_route,
        rate_limit_model,
        rate_limit_model_override,
        rate_limit_provider,
        rate_limit_provider_override,
    }
    WrPayload {
        agent,
        failure_reason,
    }
}

crate::native::inputs::required! {
    Closed {
        id,
    }
    Data {
        from_field ["from"],
    }
    Ended {
        ended_at,
        started_at,
    }
    LatestRun {
        ended_at,
        error,
        id,
        metadata,
        outcome,
        profile,
        started_at,
    }
    Payload {
        last_output,
    }
    Row {
        created_at,
        last_failure_error,
        metadata,
        outcome,
        payload,
        profile,
    }
    Rrow {
        profile,
    }
    Trow {
        assignee,
        model_override,
        provider_override,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Data {
        from_field ["from"],
    }
    Meta {
        rate_limit_model_override ["rate_limit_model_override"],
        rate_limit_provider_override ["rate_limit_provider_override"],
    }
    Payload {
        model_override ["model_override"],
        provider_override ["provider_override"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Meta {
        rate_limit_model_override_or_rate_limit_model ["rate_limit_model_override", "rate_limit_model"],
        rate_limit_provider_override_or_rate_limit_provider ["rate_limit_provider_override", "rate_limit_provider"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Payload {
        assignee,
        failure_reason,
        last_output,
        model_override,
        provider_override,
    }
}

crate::native::inputs::assign! {
    Out {
        set_rate_limit_agent ["rate_limit_agent"],
        set_rate_limit_agent_route ["rate_limit_agent_route"],
        set_rate_limit_model_override ["rate_limit_model_override"],
        set_rate_limit_provider_override ["rate_limit_provider_override"],
    }
}

crate::native::inputs::checks! {
    Data {
        source_is_kanban_default_assignee ["source"] eq => "kanban.default_assignee",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn guard_distinguishes_routes_and_manual_unblock() -> Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(super::super::kanban_db::SCHEMA_SQL)?;
        db.execute_batch(
            "INSERT INTO tasks(id,title,assignee,status,created_at) VALUES('t','T','a','ready',1);
        INSERT INTO task_runs(task_id,profile,status,started_at,ended_at,outcome) VALUES
        ('t','a','done',100,150,'rate_limited'),('t','a','done',200,250,'rate_limited');",
        )?;
        let p = Policy::new(Path::new("."), None, &json!({}), &|_| None, &|_, _| None);
        assert_eq!(
            check_respawn_guard(&db, "t", "ready", 600, &p)?,
            Some(COOLDOWN)
        );
        db.execute_batch("INSERT INTO task_events(task_id,run_id,kind,created_at) VALUES('t',2,'rate_limited',251),('t',2,'unblocked',252);")?;
        assert_eq!(check_respawn_guard(&db, "t", "ready", 300, &p)?, None);
        Ok(())
    }
    #[test]
    fn pr_handoff_is_strictly_later() -> Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(super::super::kanban_db::SCHEMA_SQL)?;
        db.execute_batch("INSERT INTO tasks(id,title,status,created_at) VALUES('t','T','ready',1);
            INSERT INTO task_comments(task_id,author,body,created_at) VALUES('t','a','https://github.com/org/repo/pull/12',100);
            INSERT INTO task_events(task_id,kind,created_at) VALUES('t','changes_requested',100);")?;
        let p = Policy::new(Path::new("."), None, &json!({}), &|_| None, &|_, _| None);
        assert_eq!(
            check_respawn_guard(&db, "t", "ready", 500, &p)?,
            Some("active_pr")
        );
        db.execute_batch("UPDATE task_events SET created_at=101")?;
        assert_eq!(check_respawn_guard(&db, "t", "ready", 500, &p)?, None);
        assert!(is_temporary_failure("", "503 Service unavailable"));
        assert!(!is_temporary_failure("", "503 quota exhausted"));
        assert!(blocker("invalid_api_key"));
        assert!(!blocker("author"));
        Ok(())
    }
}
