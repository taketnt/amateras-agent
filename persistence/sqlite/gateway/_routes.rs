//! Route fences are scoped to the namespace encoded in the session key.
use crate::persistence::{
    authority::vocabulary::RETRY_HORIZON_S, gateway::routing::route_namespace,
    sqlite::conversation::_store::retirement::RETIRED_PREFIX,
};
use rusqlite::{params, Connection, OptionalExtension, Result, Transaction};
use serde_json::{json, Value};
use std::collections::HashSet;

pub const ROUTE_FENCE_PREFIX: &str = "gateway.retired_route.v1.";
pub fn route_fence_key(namespace: &str, id: &str) -> String {
    format!("{ROUTE_FENCE_PREFIX}{namespace}:{id}")
}
pub fn entry_session_id(raw: &str) -> Option<String> {
    let entry: Value = serde_json::from_str(raw).ok()?;
    entry["session_id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
}
fn marker(db: &Connection, key: String) -> Result<Option<Value>> {
    let value: Option<String> = db
        .query_row("SELECT value FROM state_meta WHERE key=?", [key], |r| {
            r.get(0)
        })
        .optional()?;
    Ok(value.map(|v| serde_json::from_str(&v).unwrap_or_default()))
}
fn present(db: &Connection, id: &str) -> Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sessions WHERE id=?)",
        [id],
        |r| r.get(0),
    )
}
pub fn route_retired(db: &Connection, key: &str, raw: &str, now: f64) -> Result<bool> {
    let id = entry_session_id(raw).ok_or(rusqlite::Error::InvalidQuery)?;
    let ns = route_namespace(Some(key));
    if let Some(v) = marker(db, format!("{RETIRED_PREFIX}{id}"))? {
        if ns == "main" || v["own"].is_null() {
            return Ok(true);
        }
    }
    let Some(v) = marker(db, route_fence_key(ns, &id))? else {
        return Ok(false);
    };
    if v["expires"] == true
        && v["retired_at"]
            .as_f64()
            .is_some_and(|at| at < now - RETRY_HORIZON_S as f64)
    {
        return Ok(false);
    }
    Ok(ns != "main" || !present(db, &id)?)
}
pub fn upsert(tx: &Transaction<'_>, scope: &str, key: &str, entry: &str, now: f64) -> Result<bool> {
    if key.is_empty() || entry.is_empty() || route_retired(tx, key, entry, now)? {
        return Ok(false);
    }
    tx.execute("INSERT INTO gateway_routing(scope,session_key,entry_json,updated_at) VALUES(?,?,?,?)
        ON CONFLICT(scope,session_key) DO UPDATE SET entry_json=excluded.entry_json,updated_at=excluded.updated_at
        WHERE gateway_routing.entry_json IS NOT excluded.entry_json",params![scope,key,entry,now])?;
    Ok(true)
}
pub fn sweep(tx: &Transaction<'_>, mut drop_row: impl FnMut(&str, &str) -> bool) -> Result<i64> {
    let mut q = tx.prepare("SELECT scope,session_key,entry_json FROM gateway_routing")?;
    let mut rows = q.query([])?;
    let mut remove = Vec::new();
    while let Some(r) = rows.next()? {
        let key: String = r.get(1)?;
        if entry_session_id(&r.get::<_, String>(2)?).is_some_and(|id| drop_row(&key, &id)) {
            remove.push((r.get::<_, String>(0)?, key));
        }
    }
    let mut count = 0;
    for (scope, key) in remove {
        count += tx.execute(
            "DELETE FROM gateway_routing WHERE scope=? AND session_key=?",
            [scope, key],
        )? as i64;
    }
    Ok(count)
}
pub fn fence_shared_routes(
    tx: &Transaction<'_>,
    namespace: &str,
    ids: &[String],
    expiring: &[String],
    now: f64,
) -> Result<()> {
    if namespace.is_empty() || namespace.contains(':') || !now.is_finite() {
        return Err(rusqlite::Error::InvalidQuery);
    }
    tx.execute(
        "DELETE FROM state_meta WHERE key GLOB ? AND CASE WHEN json_valid(value)
        THEN json_extract(value,'$.expires') AND json_extract(value,'$.retired_at')<? ELSE 0 END",
        params![
            format!("{ROUTE_FENCE_PREFIX}*"),
            now - RETRY_HORIZON_S as f64
        ],
    )?;
    let mut dropped = HashSet::new();
    for id in ids.iter().filter(|s| !s.is_empty()) {
        let mut namespaces = vec![namespace];
        if namespace != "main" && !present(tx, id)? {
            namespaces.push("main");
        }
        for ns in namespaces {
            let value = json!({"retired_at":now,"expires":expiring.contains(id)});
            tx.execute("INSERT INTO state_meta(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                params![route_fence_key(ns,id),value.to_string()])?;
            dropped.insert((ns, id.as_str()));
        }
    }
    sweep(tx, |key, id| {
        dropped.contains(&(route_namespace(Some(key)), id))
    })?;
    Ok(())
}

crate::native::inputs::required! {
    Row {
        entry_json,
        scope,
        session_key,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Columns {
        session_id ["session_id"],
    }
    Have {
        profile_name ["profile_name"],
    }
}
