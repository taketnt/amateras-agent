//! Recover claimed default-profile obligations without opening a transport.
use super::adapter::RelayAdapter;
use crate::gateway::{
    delivery_ledger::{
        is_flood_error, routing_snapshot, DeliveryLedger, FLOOD_MARKER, RECONNECTED_MARKER,
        RECOVERED_MARKER,
    },
    outbound::targets::Target,
    platform_adapter::Outbound,
};
use serde_json::{json, Value};
use std::time::Duration;
pub const RELAY_NOT_CONNECTED: &str = "relay transport not connected";
pub const RELAY_WROTE_NOTHING: &str = "_relay_wrote_nothing";
pub const SETTLE_RETRY_DELAYS: [u64; 3] = [50, 250, 1000];

pub fn relay_refused_before_sending(row: &Value, result: &Value) -> bool {
    row[RELAY_WROTE_NOTHING] == true
        && result["success"] != true
        && matches!(
            result["error"].as_str(),
            Some(RELAY_NOT_CONNECTED | "relay transport closed")
        )
        && result["message_id"].as_str().unwrap_or("").is_empty()
        && result["ambiguous"] != true
        && result["uncertain"] != true
        && result["raw_response"]["ambiguous"] != true
}
/// Retry only the local ledger write, never a transport operation.
pub fn record_delivered(
    ledger: &DeliveryLedger<'_>,
    id: &str,
    mut wait: impl FnMut(Duration),
) -> bool {
    if id.is_empty() {
        return false;
    }
    if ledger.mark_delivered(id).is_ok() {
        return true;
    }
    for ms in SETTLE_RETRY_DELAYS {
        wait(Duration::from_millis(ms));
        if ledger.mark_delivered(id).is_ok() {
            return true;
        }
    }
    false
}
pub fn send_relay_obligation(
    ledger: &DeliveryLedger<'_>,
    adapter: &RelayAdapter,
    row: &Value,
    native_registered: bool,
    native_enabled: bool,
) -> Result<Vec<Outbound>, &'static str> {
    let id = row["obligation_id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("missing obligation")?;
    let defer = |error: &'static str| -> Result<Vec<Outbound>, &'static str> {
        let last = row["last_error"].as_str().unwrap_or("");
        let reason = if is_flood_error(last) { last } else { error };
        if !ledger
            .release_runtime_claim(id, reason)
            .map_err(|_| "ledger unavailable")?
        {
            return Err("runtime claim unavailable");
        }
        Err(error)
    };
    let platform = row["platform"].as_str().ok_or("missing platform")?;
    if native_registered
        || native_enabled
        || !(row["profile"].is_null() || row["profile"] == "" || row["profile"] == "default")
    {
        return defer("send_path_degraded");
    }
    if !adapter.ready_for("default", platform) {
        return defer(RELAY_NOT_CONNECTED);
    }
    let routing = routing_snapshot(&row["routing_metadata"]);
    if routing.get("profile").is_some_and(|v| v != "default") {
        return defer("relay profile mismatch");
    }
    let Some(scope) = routing["scope_id"]
        .as_str()
        .or_else(|| routing["user_id"].as_str())
    else {
        return defer("relay routing metadata unavailable");
    };
    let thread = match &row["thread_id"] {
        Value::Null => None,
        Value::String(v) if v.is_empty() => None,
        Value::String(v) => Some(v.clone()),
        _ => return defer("invalid relay thread"),
    };
    let target = Target {
        platform: platform.into(),
        chat_id: row["chat_id"].as_str().unwrap_or("").into(),
        thread_id: thread,
    };
    let content = row["content"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or("missing content")?;
    let marker = if row["needs_marker"] == true {
        let error = row["last_error"].as_str().unwrap_or("");
        if is_flood_error(error) {
            FLOOD_MARKER
        } else if row["runtime_recovery"] == true {
            RECONNECTED_MARKER
        } else {
            RECOVERED_MARKER
        }
    } else {
        ""
    };
    let mut plan = match adapter.send_for_platform(
        "default",
        scope,
        &target,
        &format!("{marker}{content}"),
        None,
        false,
    ) {
        Ok(p) => p,
        Err(error) => return defer(error),
    };
    for request in &mut plan {
        if let Some(meta) = request.metadata.as_mut() {
            meta["replay"] = json!(true);
            if let Some(user) = routing.get("user_id") {
                meta["user_id"] = user.clone();
            }
        }
    }
    Ok(plan)
}
