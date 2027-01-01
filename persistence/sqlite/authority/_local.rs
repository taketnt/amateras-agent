use super::{
    _local_migration::{bind_legacy_target, LEGACY_PREFIX},
    bindings::{decode, meta, refusal, sql, text},
};
use crate::{
    cron::jobs_time::{now_epoch, parse_aware},
    persistence::{
        authority::{bindings::*, vocabulary::OwnerRule},
        core::identity::SessionId,
        sqlite::conversation::_store::{
            local::{local_lineage_owner, POLICY_PREFIX},
            local_lineage::validate_local_lineage,
            retirement::{RETIRED_PREFIX, VIEWER_CLOSE_PREFIX},
            sql_common::CONTINUATION_EDGE,
            write_guards::write_guards_reject,
        },
    },
    session_rules::local_create::same_create_retry,
};
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

pub fn encoded(b: &SessionBinding) -> Value {
    let mut v = json!({"profile_id":b.profile_id,"principal_id":b.principal_id,"request_id":b.request_id,
        "session_id":b.session_id.0,"route":b.route,"entry":b.entry,"policy":b.policy,
        "lineage":b.lineage.iter().map(|id|&id.0).collect::<Vec<_>>()});
    if let Some(id) = &b.legacy_session_id {
        v["legacy_session_id"] = json!(id);
    }
    v
}
pub fn receipt(db: &Connection, id: &str) -> BindingResult<SessionBinding> {
    let bad = || refusal("storage_unavailable");
    let raw = meta(db, &format!("{POLICY_PREFIX}{id}"))?.ok_or_else(bad)?;
    let v = decode(&raw)?;
    if text(&v, "session_id")? != id {
        return Err(bad());
    }
    let lineage = match v.get("lineage") {
        Some(ids) => ids
            .as_array()
            .ok_or_else(bad)?
            .iter()
            .map(|x| x.as_str().map(SessionId::from).ok_or_else(bad))
            .collect::<BindingResult<Vec<_>>>()?,
        None => vec![SessionId::from(id)],
    };
    text(&v["entry"], "session_id")?;
    Ok(SessionBinding {
        profile_id: text(&v, "profile_id")?.into(),
        principal_id: text(&v, "principal_id")?.into(),
        request_id: text(&v, "request_id")?.into(),
        session_id: SessionId::from(id),
        route: text(&v, "route")?.into(),
        entry: v["entry"].as_object().cloned().ok_or_else(bad)?,
        policy: v["policy"].as_object().cloned().ok_or_else(bad)?,
        lineage,
        legacy_session_id: v["legacy_session_id"].as_str().map(str::to_owned),
    })
}
pub fn reserve(
    tx: &Transaction<'_>,
    b: &NewSessionBinding,
    client: Option<&Object>,
    owner: Option<&OwnerRule>,
) -> BindingResult<ReservedBinding> {
    let id = &b.session_id.0;
    let policy = json!(b.policy);
    let entry = json!(b.entry);
    if client.is_none() && !policy["client_env_json"].is_null() {
        return Err(refusal("invalid_params"));
    }
    let key = format!("{POLICY_PREFIX}{id}");
    if meta(tx, &key)?.is_some() {
        let old = receipt(tx, id)?;
        if old.profile_id != b.profile_id
            || old.principal_id != b.principal_id
            || old.request_id != b.request_id
            || old.route != b.route
            || !same_create_retry(
                &json!(old.policy),
                text(&policy, "request_json")?,
                &Value::Object(client.cloned().unwrap_or_default()),
            )
        {
            return Err(refusal("invalid_params"));
        }
        return Ok(ReservedBinding {
            binding: old,
            created: false,
        });
    }
    if meta(tx, &format!("{RETIRED_PREFIX}{id}"))?.is_some() {
        return Err(refusal("not_found"));
    }
    if tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM gateway_routing WHERE scope='' AND session_key=?)",
            [&b.route],
            |r| r.get::<_, bool>(0),
        )
        .map_err(sql)?
    {
        return Err(refusal("admission_conflict"));
    }
    let started =
        parse_aware(text(&entry, "created_at")?).ok_or_else(|| refusal("invalid_params"))?;
    if b.legacy_session_id.is_some() {
        bind_legacy_target(tx, b, owner)?;
    } else {
        if tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sessions WHERE id=?)",
                [id],
                |r| r.get::<_, bool>(0),
            )
            .map_err(sql)?
        {
            return Err(refusal("storage_unavailable"));
        }
        let request: Value =
            serde_json::from_str(text(&policy, "request_json")?).unwrap_or_default();
        let cwd = request["row_cwd"]
            .as_str()
            .or_else(|| policy["cwd"].as_str())
            .filter(|s| !s.is_empty());
        let chat = entry["origin"]["chat_id"]
            .as_str()
            .ok_or_else(|| refusal("invalid_params"))?;
        tx.execute(r#"INSERT INTO sessions(id,revision,phase,row_count,todos,source,created_source,user_id,session_key,chat_id,chat_type,
            model,cwd,profile_name,origin_json,started_at,project_id) VALUES(?,0,'new',0,'{"revision":0,"todos":[]}',?,?,?,?,?,'dm',?,?,?,?,?,?)"#,
            params![id,text(&policy,"source")?,b.created_source,b.principal_id,b.route,chat,policy["model"].as_str(),
                cwd,b.profile_id,entry["origin"].to_string(),started,request["project_id"].as_str().filter(|s|!s.trim().is_empty())]).map_err(sql)?;
    }
    let binding = SessionBinding {
        profile_id: b.profile_id.clone(),
        principal_id: b.principal_id.clone(),
        request_id: b.request_id.clone(),
        session_id: b.session_id.clone(),
        route: b.route.clone(),
        entry: b.entry.clone(),
        policy: b.policy.clone(),
        lineage: b
            .lineage
            .clone()
            .unwrap_or_else(|| vec![b.session_id.clone()]),
        legacy_session_id: b.legacy_session_id.clone(),
    };
    tx.execute(
        "INSERT INTO gateway_routing(scope,session_key,entry_json,updated_at) VALUES('',?,?,?)",
        params![b.route, entry.to_string(), started],
    )
    .map_err(sql)?;
    let mut v = encoded(&binding);
    if b.lineage.is_none() {
        if let Some(m) = v.as_object_mut() {
            m.remove("lineage");
        }
    }
    tx.execute(
        "INSERT INTO state_meta(key,value) VALUES(?,?)",
        params![key, v.to_string()],
    )
    .map_err(sql)?;
    Ok(ReservedBinding {
        binding,
        created: true,
    })
}
pub fn idle(tx: &Transaction<'_>, id: &str) -> BindingResult<bool> {
    let busy:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM session_admissions WHERE target_session_id=?1 AND status IN ('queued','started','unknown')
        UNION ALL SELECT 1 FROM worker_executions WHERE session_id=?1 AND status IN ('registered','running','unknown'))",[id],|r|r.get(0)).map_err(sql)?;
    Ok(!busy && !write_guards_reject(tx, id, true).map_err(sql)?)
}
pub fn end_idle(
    tx: &Transaction<'_>,
    id: &str,
    target: &str,
    reason: &str,
) -> BindingResult<usize> {
    if !idle(tx, id)? || !idle(tx, target)? {
        return Ok(0);
    }
    if receipt(tx, id)?.current_target().0 != target {
        return Err(refusal("chain_moved"));
    }
    tx.execute("UPDATE sessions SET ended_at=?,end_reason=?,runtime_generation=runtime_generation+1 WHERE id=? AND ended_at IS NULL",
        params![now_epoch(),reason,target]).map_err(sql)
}
pub fn local_ids(db: &Connection, boot: bool) -> BindingResult<Vec<SessionId>> {
    let mut q=db.prepare("SELECT substr(key,length(?1)+1) FROM state_meta m WHERE key GLOB ?1||'*' AND
        (?2=0 OR NOT EXISTS(SELECT 1 FROM sessions WHERE id=json_extract(m.value,'$.entry.session_id') AND ended_at IS NOT NULL
            AND COALESCE(end_reason,'')!='compression') OR EXISTS(SELECT 1 FROM session_admissions WHERE target_session_id=substr(m.key,length(?1)+1)
            AND status IN ('queued','started','unknown')) OR EXISTS(SELECT 1 FROM state_meta WHERE key=?3||substr(m.key,length(?1)+1)))").map_err(sql)?;
    let rows = q
        .query_map(params![POLICY_PREFIX, boot, VIEWER_CLOSE_PREFIX], |r| {
            Ok(SessionId(r.get(0)?))
        })
        .map_err(sql)?;
    rows.collect::<rusqlite::Result<_>>().map_err(sql)
}
pub(super) fn routed(db: &Connection, b: &SessionBinding) -> BindingResult<Value> {
    let raw: String = db
        .query_row(
            "SELECT entry_json FROM gateway_routing WHERE scope='' AND session_key=?",
            [&b.route],
            |r| r.get(0),
        )
        .map_err(sql)?;
    let entry = decode(&raw)?;
    if text(&entry, "session_id")? != b.current_target().0 {
        return Err(refusal("chain_moved"));
    }
    Ok(entry)
}
pub fn restorable(db: &Connection, b: &SessionBinding) -> BindingResult<SessionBinding> {
    let mut next = b.clone();
    let mut q=db.prepare(&format!("SELECT c.id,c.session_key,c.chat_id,c.user_id FROM sessions p JOIN sessions c ON c.parent_session_id=p.id
        WHERE p.id=? AND {CONTINUATION_EDGE} LIMIT 2")).map_err(sql)?;
    loop {
        let mut rows = q.query([next.current_target().0]).map_err(sql)?;
        let Some(row) = rows.next().map_err(sql)? else {
            break;
        };
        let id = SessionId(row.get(0).map_err(sql)?);
        if row.get::<_, String>(1).map_err(sql)? != b.route
            || row.get::<_, String>(2).map_err(sql)? != b.session_id.0
            || row.get::<_, String>(3).map_err(sql)? != b.principal_id
            || rows.next().map_err(sql)?.is_some()
            || next.lineage.contains(&id)
        {
            return Err(refusal("chain_moved"));
        }
        next.entry.insert("session_id".into(), json!(id.0));
        next.lineage.push(id);
    }
    if next != *b {
        routed(db, b)?;
    }
    validate_local_lineage(db, &encoded(&next)).map_err(refusal)?;
    Ok(next)
}
pub fn publish(
    tx: &Transaction<'_>,
    old: &SessionBinding,
    new: &SessionBinding,
) -> BindingResult<()> {
    if receipt(tx, &old.session_id.0)? != *old
        || old.route != new.route
        || old.session_id != new.session_id
        || old.profile_id != new.profile_id
        || old.principal_id != new.principal_id
        || !new.lineage.starts_with(&old.lineage)
    {
        return Err(refusal("chain_moved"));
    }
    routed(tx, old)?;
    validate_local_lineage(tx, &encoded(new)).map_err(refusal)?;
    let key = format!("{POLICY_PREFIX}{}", old.session_id.0);
    let raw = meta(tx, &key)?.ok_or_else(|| refusal("chain_moved"))?;
    // Unknown fields (including the user's explicit policy picks) belong to
    // the logical conversation and must survive a physical target change.
    let mut saved = decode(&raw)?;
    let updated = encoded(new);
    for (field, value) in updated
        .as_object()
        .ok_or_else(|| refusal("storage_unavailable"))?
    {
        saved[field] = value.clone();
    }
    if tx.execute("UPDATE gateway_routing SET entry_json=?,updated_at=? WHERE scope='' AND session_key=? AND json_extract(entry_json,'$.session_id')=?",
        params![json!(new.entry).to_string(),now_epoch(),new.route,old.current_target().0]).map_err(sql)?!=1
        || tx.execute("UPDATE state_meta SET value=? WHERE key=? AND value=?",params![saved.to_string(),key,raw]).map_err(sql)?!=1{
        return Err(refusal("chain_moved"))
    }
    Ok(())
}
pub fn reset_target(tx: &Transaction<'_>, parent: &str, entry: &Object) -> BindingResult<()> {
    use crate::session_rules::surfaces::created_surface;
    let owner = local_lineage_owner(tx, parent).map_err(sql)?;
    let old = receipt(tx, &owner)?;
    if validate_local_lineage(tx, &encoded(&old)).map_err(refusal)? != parent {
        return Err(refusal("admission_conflict"));
    }
    let input = json!(entry);
    let child = text(&input, "session_id")?.to_owned();
    if input["session_key"] != old.route || child == parent || child == owner {
        return Err(refusal("admission_conflict"));
    }
    if meta(tx, &format!("{RETIRED_PREFIX}{child}"))?.is_some() {
        return Err(refusal("not_found"));
    }
    let (prior,created,route):(Option<String>,Option<String>,String)=tx.query_row(
        "SELECT source,created_source,session_key FROM sessions WHERE id=? AND chat_id=? AND user_id=?
         AND session_key=? AND coalesce(end_reason,'')<>'compression'",
        params![parent,owner,old.principal_id,old.route],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))
        .optional().map_err(sql)?.ok_or_else(||refusal("admission_conflict"))?;
    super::_runtime_guards::require_target_advanceable(tx, &[owner.clone(), parent.into()])?;
    let policy = json!(old.policy);
    let source = text(&policy, "source")?;
    let surface = created_surface(created.as_deref()).or_else(|| created_surface(Some(source)));
    let now = now_epoch();
    // Carry route identity and tool pins. Titles, projects, usage, prompts,
    // todos and transcript rows belong to the conversation that just ended.
    let count=tx.execute(r#"INSERT INTO sessions(
        id,revision,phase,row_count,todos,source,created_source,user_id,session_key,chat_id,chat_type,
        model,cwd,profile_name,origin_json,started_at,parent_session_id,model_config,
        tool_names,thread_id,display_name,git_branch,git_repo_root)
        SELECT ?,0,'new',0,'{"revision":0,"todos":[]}',?,?,user_id,session_key,chat_id,chat_type,
        ?,coalesce(nullif(?,''),cwd),profile_name,origin_json,?,id,?,
        tool_names,thread_id,display_name,git_branch,git_repo_root FROM sessions WHERE id=?"#,
        params![child,source,surface,policy["model"].as_str(),policy["cwd"].as_str(),now,
        json!({"_reset_from":parent}).to_string(),parent]).map_err(sql)?;
    if count != 1 {
        return Err(refusal("not_found"));
    }
    if tx.execute("UPDATE sessions SET ended_at=?,end_reason='session_reset' WHERE id=?",params![now,parent]).map_err(sql)?!=1
      || tx.execute("UPDATE sessions SET runtime_generation=runtime_generation+1,runtime_revision=runtime_revision+1 WHERE id=?",[&owner]).map_err(sql)?!=1{
        return Err(refusal("chain_moved"))
    }
    if let Some(source) = prior.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        if tx
            .execute(
                "INSERT INTO conversation_generations(source,session_key,generation) VALUES(?,?,1)
            ON CONFLICT(source,session_key) DO UPDATE SET generation=generation+1",
                params![source, route.trim()],
            )
            .map_err(sql)?
            != 1
        {
            return Err(refusal("chain_moved"));
        }
    }
    let mut next = old.clone();
    next.entry = entry.clone();
    next.lineage.push(SessionId(child));
    publish(tx, &old, &next)
}
pub fn release_handed_off_receipts(
    tx: &Transaction<'_>,
    lanes: &HashSet<String>,
) -> BindingResult<HashMap<String, (String, String)>> {
    let mut moved = HashMap::new();
    for id in local_ids(tx, false)? {
        let b = receipt(tx, &id.0)?;
        let target = b.current_target();
        let source:Option<String>=tx.query_row("SELECT source FROM sessions WHERE id=? AND session_key IS NOT NULL AND session_key!=?",
            params![target.0,b.route],|r|r.get(0)).optional().map_err(sql)?;
        let Some(source) = source.filter(|s| lanes.contains(s)) else {
            continue;
        };
        if validate_local_lineage(tx, &encoded(&b)).is_err() {
            continue;
        }
        for previous in b.lineage.iter().filter(|s| **s != target) {
            let n=tx.execute("UPDATE sessions SET (session_key,source,user_id,chat_id,chat_type,thread_id,display_name,origin_json)=
                (SELECT session_key,source,user_id,chat_id,chat_type,thread_id,display_name,origin_json FROM sessions WHERE id=?)
                WHERE id=? AND session_key=?",params![target.0,previous.0,b.route]).map_err(sql)?;
            if n != 1 {
                return Err(refusal("chain_moved"));
            }
        }
        tx.execute(
            "DELETE FROM state_meta WHERE key IN (?,?)",
            [
                format!("{POLICY_PREFIX}{}", id.0),
                format!("{LEGACY_PREFIX}{}", id.0),
            ],
        )
        .map_err(sql)?;
        moved.insert(id.0, (target.0, source));
    }
    Ok(moved)
}
