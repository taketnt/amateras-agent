//! Read-only projections over the authorized SQLite gateway admission ledger.
use super::api_server_runs::terminal_run_status;
use rusqlite::{params, Connection, Error, Result};
use serde_json::{json, Value};
pub fn store_error_response(reason: &str) -> (u16, Value, Value) {
    let status = match reason {
        "invalid_params" => 400,
        "runtime_draining" | "storage_unavailable" | "chain_moved" | "admission_queued" => 503,
        _ => 409,
    };
    let headers = if reason == "admission_queued" {
        json!({"x-should-retry":"false"})
    } else if status == 503 {
        json!({"Retry-After":"1"})
    } else {
        json!({})
    };
    (
        status,
        headers,
        json!({"error":{"message":reason,"code":reason,"type":if status==503{"server_error"}else{"invalid_request_error"}}}),
    )
}
pub fn run_admission(db: &Connection, run_id: &str, alias: Option<&str>) -> Result<Option<Value>> {
    if run_id.is_empty() {
        return Err(Error::InvalidQuery);
    }
    let mut stmt = db.prepare(
        "SELECT seq,admission_id,principal_id,request_id,target_session_id,payload_json,
        status,outcome,owner_epoch,generation FROM session_admissions WHERE principal_id='api' AND
        ((?2 IS NULL AND request_id=?1) OR (?2 IS NOT NULL AND admission_id=?2)) LIMIT 2",
    )?;
    let mut rows = stmt.query(params![run_id, alias])?;
    let Some(r) = rows.next()? else {
        return Ok(None);
    };
    let payload: Value =
        serde_json::from_str(&r.get::<_, String>(5)?).map_err(|_| Error::InvalidQuery)?;
    let row = json!({"seq":r.get::<_,i64>(0)?,"admission_id":r.get::<_,String>(1)?,"principal_id":"api",
        "request_id":r.get::<_,String>(3)?,"target_session_id":r.get::<_,String>(4)?,"payload":payload,
        "status":r.get::<_,String>(6)?,"outcome":r.get::<_,Option<String>>(7)?,
        "owner_epoch":r.get::<_,Option<i64>>(8)?,"generation":r.get::<_,Option<i64>>(9)?});
    if rows.next()?.is_some() {
        return Err(Error::InvalidQuery);
    }
    Ok(Some(row))
}
/// The live snapshot and saved result must come from this owner's scoped repository.
pub fn run_projection(run_id: &str, row: &Value, saved: &Value, live: &Value) -> Value {
    let result = &saved["result"];
    let terminal = row["status"] == "terminal";
    let mut status = match row["status"].as_str() {
        Some("queued") => "queued",
        Some("started") => "running",
        Some("terminal") => match row["outcome"].as_str() {
            Some("steering") => "running",
            Some("steered") => "completed",
            Some(s) => s,
            None => "unknown",
        },
        _ => "unknown",
    }
    .to_owned();
    if terminal {
        if result["interrupted"] == true || row["outcome"] == "interrupted" {
            status = "cancelled".into()
        } else if result["failed"] == true
            || result["error"].as_str().is_some_and(|s| !s.is_empty())
        {
            status = "failed".into()
        } else if row["outcome"] == "completed" && saved.is_object() {
            status = terminal_run_status(result)["status"]
                .as_str()
                .unwrap_or("failed")
                .into()
        }
    }
    let current = row["status"] == "started"
        && !row["generation"].is_null()
        && row["generation"] == live["generation"]
        && row["target_session_id"] == live["session_id"]
        && row["owner_epoch"] == live["owner_epoch"];
    let pending = if current {
        live["pending_controls"]
            .as_array()
            .cloned()
            .unwrap_or_default()
    } else {
        vec![]
    };
    if pending.iter().any(|v| v["kind"] == "approval") {
        status = "waiting_for_approval".into()
    }
    let mut projection = if current {
        live["progress"].as_object().cloned().unwrap_or_default()
    } else {
        Default::default()
    };
    let data = json!({"pending_controls":pending,"run_id":run_id,"status":status,"session_id":row["target_session_id"],
        "admission_id":row["admission_id"],"execution_generation":row["generation"],
        "output":result["final_response"].as_str().unwrap_or(""),"usage":saved.get("usage").cloned().unwrap_or_else(||json!({}))});
    if let Value::Object(fields) = data {
        projection.extend(fields)
    }
    Value::Object(projection)
}
pub fn interrupt_claim(
    row: &Value,
    epoch: i64,
    generation: i64,
    interrupt: impl FnOnce(&str, i64, i64) -> bool,
) -> bool {
    let Some(id) = row["admission_id"].as_str().filter(|s| !s.is_empty()) else {
        return false;
    };
    row["principal_id"] == "api"
        && row["status"] == "started"
        && row["owner_epoch"] == epoch
        && row["generation"] == generation
        && interrupt(id, epoch, generation)
}
