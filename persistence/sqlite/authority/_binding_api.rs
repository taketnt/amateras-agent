use super::bindings::{decode, meta, refusal, sql, text};
use crate::persistence::{
    authority::{
        admissions::{raise_gate, AdmissionGate},
        bindings::{ApiBinding, BindingResult, NewApiBinding},
    },
    core::identity::SessionId,
    sqlite::conversation::_store::{
        local::{API_BINDING_PREFIX, API_DECLARED_PREFIX},
        retirement::RETIRED_PREFIX,
    },
};
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde_json::{json, Value};

pub fn declared_session(db: &Connection, key: &str) -> BindingResult<Option<SessionId>> {
    Ok(meta(db, &format!("{API_DECLARED_PREFIX}{key}"))?.map(SessionId))
}
fn declare(tx: &Transaction<'_>, key: &str, id: &str) -> BindingResult<()> {
    if let Some(owner) = declared_session(tx, key)? {
        if owner.0 != id {
            return Err(refusal("admission_conflict"));
        }
    } else {
        tx.execute(
            "INSERT INTO state_meta(key,value) VALUES(?,?)",
            params![format!("{API_DECLARED_PREFIX}{key}"), id],
        )
        .map_err(sql)?;
    }
    Ok(())
}
pub fn api_binding(db: &Connection, id: &str) -> BindingResult<Option<ApiBinding>> {
    let Some(raw) = meta(db, &format!("{API_BINDING_PREFIX}{id}"))? else {
        return Ok(None);
    };
    let v = decode(&raw)?;
    if text(&v, "session_id")? != id {
        return Err(refusal("storage_unavailable"));
    }
    let entry = v["entry"]
        .as_object()
        .cloned()
        .ok_or_else(|| refusal("storage_unavailable"))?;
    let mut b = ApiBinding::new(
        text(&v, "profile_id")?.into(),
        SessionId::from(id),
        text(&v, "route")?.into(),
        entry,
    );
    b.declared_key = v["declared_key"].as_str().map(str::to_owned);
    b.storage_source = v["storage_source"].as_str().unwrap_or("api_server").into();
    b.room_identity = serde_json::from_value(v["room_identity"].clone())
        .map_err(|_| refusal("storage_unavailable"))?;
    b.room_generation = v["room_generation"].as_i64().unwrap_or(0);
    Ok(Some(b))
}

pub fn bind_api(
    tx: &Transaction<'_>,
    b: &NewApiBinding,
    gate: AdmissionGate<'_>,
    walked: Option<&SessionId>,
    profile: &str,
) -> BindingResult<()> {
    raise_gate(gate)?;
    let id = &b.session_id.0;
    if meta(tx, &format!("{RETIRED_PREFIX}{id}"))?.is_some() {
        return Err(refusal("not_found"));
    }
    if walked.is_some_and(|old| old != &b.session_id) {
        return Err(refusal("chain_moved"));
    }
    if let Some(old) = api_binding(tx, id)? {
        if old.storage_source != b.storage_source || old.profile_id != profile {
            return Err(refusal("permission_denied"));
        }
        if old.route != b.route || (b.declared_key.is_some() && old.declared_key != b.declared_key)
        {
            return Err(refusal("admission_conflict"));
        }
        return Ok(());
    }
    let mut receipt = Value::Object(b.receipt.clone());
    if receipt["profile_id"].as_str().is_some_and(|p| p != profile) {
        return Err(refusal("permission_denied"));
    }
    receipt["profile_id"] = json!(profile);
    receipt["storage_source"] = json!(b.storage_source);
    receipt["route"] = json!(b.route);
    receipt["entry"] = json!(b.entry);
    receipt["declared_key"] = json!(b.declared_key);
    if let Some(key) = &b.declared_key {
        declare(tx, key, id)?;
    }
    let room = b.storage_source == "bot_room";
    if let Some(row) =
        crate::persistence::sqlite::conversation::_store::sessions::get_session(tx, id)
            .map_err(sql)?
    {
        if row["source"] != b.storage_source {
            return Err(refusal("permission_denied"));
        }
        if room && row["title"].as_str() != b.title.as_deref() {
            return Err(refusal("admission_conflict"));
        }
        if let Some(key) = row["session_key"]
            .as_str()
            .filter(|s| !s.is_empty() && *s != b.route)
        {
            if Some(key) != b.declared_key.as_deref().or(b.caller_key.as_deref()) {
                return Err(refusal("admission_conflict"));
            }
            declare(tx, key, id)?;
            receipt["declared_key"] = json!(key);
        }
    }
    if room
        && tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sessions WHERE title=? AND id!=?)",
                params![b.title, id],
                |r| r.get::<_, bool>(0),
            )
            .map_err(sql)?
    {
        return Err(refusal("admission_conflict"));
    }
    let held: Option<String> = tx
        .query_row(
            "SELECT entry_json FROM gateway_routing WHERE scope='' AND session_key=?",
            [&b.route],
            |r| r.get(0),
        )
        .optional()
        .map_err(sql)?;
    if let Some(raw) = held {
        let old = decode(&raw)?;
        let other = text(&old, "session_id")?;
        if other != id && meta(tx, &format!("{API_BINDING_PREFIX}{other}"))?.is_some() {
            return Err(refusal("admission_conflict"));
        }
    }
    tx.execute(
        r#"INSERT INTO sessions(id,revision,phase,row_count,todos,source,title,hidden,started_at)
        VALUES(?,0,'new',0,'{"revision":0,"todos":[]}',?,?,?,?) ON CONFLICT(id) DO NOTHING"#,
        params![id, b.storage_source, b.title, room, b.started_at],
    )
    .map_err(sql)?;
    tx.execute("UPDATE sessions SET session_key=?,chat_id=?,user_id=?,chat_type='dm',origin_json=? WHERE id=?",
        params![b.route,id,b.origin.get("user_id").and_then(Value::as_str),json!(b.origin).to_string(),id]).map_err(sql)?;
    tx.execute("INSERT INTO gateway_routing(scope,session_key,entry_json,updated_at) VALUES('',?,?,?)
        ON CONFLICT(scope,session_key) DO UPDATE SET entry_json=excluded.entry_json,updated_at=excluded.updated_at",
        params![b.route,json!(b.entry).to_string(),b.started_at]).map_err(sql)?;
    tx.execute(
        "INSERT INTO state_meta(key,value) VALUES(?,?)",
        params![format!("{API_BINDING_PREFIX}{id}"), receipt.to_string()],
    )
    .map_err(sql)?;
    Ok(())
}
