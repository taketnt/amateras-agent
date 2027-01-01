//! Durable prompts use the profile's state_meta store. Never persist the answer body.
use super::session_contract::{AuthorityRefusal, SessionResult};
use crate::persistence::housekeeping::state_meta::{MetaKey, StateMetaRepository};
use serde_json::{json, Value};
use std::sync::Mutex;
pub const KEY_PREFIX: &str = "gateway.prompts.v1.";
pub const RETAINED_SETTLED: usize = 16;
static WRITE: Mutex<()> = Mutex::new(());
fn unavailable<T>(_: T) -> AuthorityRefusal {
    AuthorityRefusal::new("storage_unavailable")
}
fn key(id: &str) -> SessionResult<String> {
    if id.is_empty() {
        return Err(AuthorityRefusal::new("invalid_params"));
    }
    Ok(format!("{KEY_PREFIX}{id}"))
}
fn decode(raw: Option<&str>) -> Vec<Value> {
    let mut rows: Vec<Value> = raw
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_default();
    rows.retain(|r| r["prompt_id"].is_string());
    rows
}
fn read(repo: &impl StateMetaRepository, id: &str) -> SessionResult<Vec<Value>> {
    let key = key(id)?;
    Ok(decode(
        repo.get(MetaKey::new(&key).map_err(unavailable)?)
            .map_err(unavailable)?
            .as_deref(),
    ))
}
fn update<T>(
    repo: &mut impl StateMetaRepository,
    id: &str,
    change: impl Fn(&mut Vec<Value>) -> SessionResult<T>,
) -> SessionResult<T> {
    let name = key(id)?;
    let k = MetaKey::new(&name).map_err(unavailable)?;
    let _guard = WRITE.lock().map_err(unavailable)?;
    for _ in 0..8 {
        let raw = repo.get(k).map_err(unavailable)?;
        let mut rows = decode(raw.as_deref());
        let before = rows.clone();
        let result = change(&mut rows)?;
        if before == rows {
            return Ok(result);
        }
        let mut remove = rows
            .iter()
            .filter(|r| r["state"] != "open")
            .count()
            .saturating_sub(RETAINED_SETTLED);
        rows.retain(|r| {
            if remove > 0 && r["state"] != "open" {
                remove -= 1;
                false
            } else {
                true
            }
        });
        let new = serde_json::to_string(&rows).map_err(unavailable)?;
        if let Some(old) = raw {
            if !repo.replace(k, &old, &new).map_err(unavailable)? {
                continue;
            }
        } else {
            repo.set(k, &new).map_err(unavailable)?
        }
        return Ok(result);
    }
    Err(unavailable(()))
}
pub fn record_open(
    repo: &mut impl StateMetaRepository,
    id: &str,
    request: &Value,
) -> SessionResult<bool> {
    let prompt = request["prompt_id"]
        .as_str()
        .ok_or_else(|| AuthorityRefusal::new("invalid_params"))?;
    let mut row = json!({"session_id":id,"prompt_id":prompt,"state":"open","choices":request["choices"].as_array().cloned().unwrap_or_default()});
    for k in [
        "kind",
        "execution_generation",
        "owner_epoch",
        "created_at",
        "deadline_at",
    ] {
        row[k] = request[k].clone()
    }
    for k in ["question", "multi_select"] {
        if !request[k].is_null() {
            row[k] = request[k].clone()
        }
    }
    update(repo, id, |rows| {
        if rows.iter().any(|r| r["prompt_id"] == prompt) {
            return Ok(false);
        }
        rows.push(row.clone());
        Ok(true)
    })
}
fn finish(
    repo: &mut impl StateMetaRepository,
    id: &str,
    prompt: &str,
    state: &str,
    live: Option<f64>,
) -> SessionResult<bool> {
    update(repo, id, |rows| {
        let Some(row) = rows.iter_mut().find(|r| r["prompt_id"] == prompt) else {
            rows.push(json!({"session_id":id,"prompt_id":prompt,"state":state}));
            return Ok(false);
        };
        if row["state"] != "open" {
            return Ok(false);
        }
        if let Some(now) = live {
            row["state"] = json!("answered");
            row["delivery"] = json!("live");
            row["settled_at"] = json!(now)
        } else {
            row["state"] = json!(state)
        }
        Ok(true)
    })
}
pub fn settle(
    repo: &mut impl StateMetaRepository,
    id: &str,
    prompt: &str,
    state: &str,
) -> SessionResult<bool> {
    if !matches!(state, "settled" | "expired" | "invalidated") {
        return Err(AuthorityRefusal::new("invalid_params"));
    }
    finish(repo, id, prompt, state, None)
}
pub fn record_live_answer(
    repo: &mut impl StateMetaRepository,
    id: &str,
    prompt: &str,
    now: f64,
) -> SessionResult<()> {
    finish(repo, id, prompt, "settled", Some(now)).map(|_| ())
}
fn late(r: &Value, now: f64) -> bool {
    r["deadline_at"].as_f64().is_some_and(|d| now >= d)
}
pub struct Answer<'a> {
    pub kind: &'a str,
    pub generation: u64,
    pub epoch: u64,
    pub now: f64,
    pub principal: &'a str,
    pub lost: &'a [u64],
    pub skipped: bool,
}
fn stale(field: &str) -> AuthorityRefusal {
    AuthorityRefusal::with_context("stale_generation", Some(field), None)
}
fn check(row: &Value, a: &Answer<'_>) -> SessionResult<&'static str> {
    if !row["kind"].is_null() && row["kind"] != a.kind {
        return Err(AuthorityRefusal::with_context(
            "invalid_params",
            Some("kind"),
            None,
        ));
    }
    if !row["execution_generation"].is_null() && row["execution_generation"] != a.generation {
        return Err(stale("execution_generation"));
    }
    let open = row["state"] == "open";
    if row["state"] == "invalidated"
        || (open && a.kind == "approval" && row["owner_epoch"] != a.epoch)
    {
        return Ok("invalidated");
    }
    if row["state"] == "expired" || (open && late(row, a.now)) {
        return Ok("expired");
    }
    if row["state"] == "settled" && !row["owner_epoch"].is_null() && row["owner_epoch"] != a.epoch {
        return Err(stale("prompt_id"));
    }
    Ok(if open { "answered" } else { "already_resolved" })
}
fn refuse(verdict: &str) -> SessionResult<()> {
    match verdict {
        "invalidated" => Err(AuthorityRefusal::new("stale_epoch")),
        "expired" => Err(stale("deadline_at")),
        _ => Ok(()),
    }
}
pub fn check_live_answer(
    repo: &impl StateMetaRepository,
    id: &str,
    prompt: &str,
    a: &Answer<'_>,
) -> SessionResult<()> {
    if let Some(r) = read(repo, id)?.iter().find(|r| r["prompt_id"] == prompt) {
        refuse(check(r, a)?)?
    }
    Ok(())
}
pub fn answer(
    repo: &mut impl StateMetaRepository,
    id: &str,
    prompt: &str,
    a: &Answer<'_>,
) -> SessionResult<(&'static str, Option<Value>)> {
    let result = update(repo, id, |rows| {
        let Some(r) = rows.iter_mut().find(|r| r["prompt_id"] == prompt) else {
            return Ok(("untracked", None));
        };
        let mut verdict = check(r, a)?;
        if verdict == "answered" {
            if r["owner_epoch"] == a.epoch {
                return Ok(("untracked", Some(r.clone())));
            }
            if !r["execution_generation"]
                .as_u64()
                .is_some_and(|g| a.lost.contains(&g))
            {
                return Err(stale("execution_generation"));
            }
            r["delivery"] = json!("restored");
            r["principal_id"] = json!(a.principal);
            if a.skipped {
                r["skipped"] = json!(true)
            }
        }
        if verdict != "already_resolved" && r["state"] != verdict {
            r["state"] = json!(verdict);
            r["settled_at"] = json!(a.now)
        }
        if verdict == "answered" {
            verdict = "accepted"
        }
        Ok((verdict, Some(r.clone())))
    })?;
    refuse(result.0)?;
    Ok(result)
}
pub fn release(
    repo: &mut impl StateMetaRepository,
    id: &str,
    prompt: &str,
    principal: &str,
) -> SessionResult<()> {
    update(repo, id, |rows| {
        if let Some(row) = rows
            .iter_mut()
            .find(|r| {
                r["prompt_id"] == prompt
                    && r["state"] == "answered"
                    && r["delivery"] == "restored"
                    && r["principal_id"] == principal
            })
            .and_then(Value::as_object_mut)
        {
            for k in ["settled_at", "delivery", "principal_id", "skipped"] {
                row.remove(k);
            }
            row.insert("state".into(), json!("open"));
        }
        Ok(())
    })
}
pub fn reconcile_at_boot(
    repo: &mut impl StateMetaRepository,
    epoch: u64,
    now: f64,
) -> SessionResult<usize> {
    let mut count = 0;
    for entry in repo
        .list_prefix(MetaKey::new(KEY_PREFIX).map_err(unavailable)?)
        .map_err(unavailable)?
    {
        let Some(id) = entry.key.strip_prefix(KEY_PREFIX).filter(|s| !s.is_empty()) else {
            continue;
        };
        if update(repo, id, |rows| {
            let mut changed = false;
            for r in rows.iter_mut().filter(|r| r["state"] == "open") {
                let state = if r["kind"] == "approval" && r["owner_epoch"] != epoch {
                    "invalidated"
                } else if late(r, now) {
                    "expired"
                } else {
                    continue;
                };
                r["state"] = json!(state);
                r["settled_at"] = json!(now);
                changed = true;
            }
            Ok(changed)
        })? {
            count += 1
        }
    }
    Ok(count)
}
pub fn restorable(
    repo: &impl StateMetaRepository,
    id: &str,
    epoch: u64,
    now: f64,
    lost: &[u64],
) -> SessionResult<Vec<Value>> {
    Ok(read(repo,id)?.into_iter().filter(|r|r["state"]=="open"&&r["kind"]=="clarify"&&r["owner_epoch"]!=epoch&&r["execution_generation"].as_u64().is_some_and(|g|lost.contains(&g))&&!late(r,now)).map(|r|{
json!({"kind":"clarify","prompt_id":r["prompt_id"],"execution_generation":r["execution_generation"],"question":r["question"].as_str().unwrap_or(""),"choices":r["choices"].as_array().cloned().unwrap_or_default(),"multi_select":r["multi_select"]==true,"created_at":r["created_at"],"deadline_at":r["deadline_at"],"remaining_s":r["deadline_at"].as_f64().map(|d|(d-now).max(0.0)),"restored":true})
}).collect())
}

pub const CAS_ATTEMPTS: usize = 8;

crate::native::inputs::required! {
    Found {
        deadline_at,
        execution_generation,
        prompt_id,
        state,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Found {
        deadline_at,
        delivery,
        execution_generation,
        kind,
        owner_epoch,
        principal_id,
    }
}

crate::native::inputs::assign! {
    Found {
        set_skipped ["skipped"] => true,
        set_state ["state"],
    }
}

crate::native::inputs::checks! {
    Found {
        deadline_at_is_not_null ["deadline_at"] ne => null,
        kind_is_approval ["kind"] eq => "approval",
        kind_is_not_clarify ["kind"] ne => "clarify",
    }
}
