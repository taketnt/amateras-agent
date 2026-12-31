//! Authorized status and context readings from the session owner.
use super::{
    session_ancillary::physical_target,
    session_controls::{fields, AuthorityConnection, ControlResult},
    session_transcript::load_transcript,
    session_usage::snapshot_usage,
};
use crate::persistence::core::errors::AuthorityRefusal;
use rusqlite::Connection;
use serde_json::{json, Value};

pub fn tui_read(policy: &Value, name: &str) -> bool {
    policy["source"] == "tui" && matches!(name, "status" | "context")
}

pub fn idle_gauge(payload: &Value, window: u64) -> Value {
    let source = payload["context_source"].as_str().unwrap_or("");
    let anchored = payload["context_used"].as_u64().unwrap_or_default();
    let measured =
        anchored > 0 && matches!(source, "provider_usage" | "provider_usage_plus_estimate");
    let used = if measured {
        anchored
    } else {
        payload["estimated_total"].as_u64().unwrap_or_default()
    };
    if window == 0 || used == 0 || payload["context_max"].as_u64().unwrap_or_default() > 0 {
        return json!({});
    }
    let used = used.min(window);
    json!({"context_max":window,"context_used":used,
        "context_percent":(used as f64/window as f64*100.0).round_ties_even() as u64,
        "context_estimated":!measured || source!="provider_usage",
        "context_source":if measured{source}else{"local_estimate"}})
}

pub fn context_breakdown(
    c: &AuthorityConnection,
    p: &Value,
    db: &Connection,
    local: bool,
    live: Option<&Value>,
    window: u64,
    estimate: impl FnOnce(&str, &[Value]) -> ControlResult,
) -> ControlResult {
    fields(p, &["session_id", "profile"])?;
    let sid = physical_target(db, c.session(p, "session:read")?, local)?;
    let storage = |_: rusqlite::Error| AuthorityRefusal::new("storage_unavailable");
    let rows = load_transcript(db, &sid).map_err(storage)?;
    let stats = snapshot_usage(db, &sid, live)
        .map_err(storage)?
        .ok_or_else(|| AuthorityRefusal::new("not_found"))?;
    let usage = if stats["usage"].is_object() {
        &stats["usage"]
    } else {
        &stats
    };
    let estimate = estimate(&sid, &rows)?;
    project_reading(usage, &stats, &estimate, window)
}

// Keep the wire schema closed. The estimate is local state: it can
// contain full prompts, raw rules and cache bookkeeping.
fn project_reading(usage: &Value, stats: &Value, estimate: &Value, window: u64) -> ControlResult {
    use crate::tui_gateway::contracts::{
        base::Spec, sessions::wire::SessionContextBreakdownResult,
    };
    let active = estimate["context_max"].as_u64().is_some_and(|n| n > 0);
    let mut result = json!({"categories":estimate["categories"].as_array().cloned().unwrap_or_default(),
        "estimated_total":estimate["estimated_total"].as_u64().unwrap_or_default(),
        "context_max":0,"context_used":0,"context_percent":0,"context_estimated":false,
        "context_source":"provider_usage","model":""});
    for k in [
        "context_max",
        "context_used",
        "context_percent",
        "context_estimated",
        "context_source",
        "model",
    ] {
        let preferred = if active || k == "model" {
            estimate.get(k)
        } else {
            None
        };
        if let Some(value) = preferred
            .filter(|v| !v.is_null() && (k != "model" || *v != ""))
            .or_else(|| usage.get(k))
            .or_else(|| stats.get(k))
            .filter(|v| !v.is_null())
        {
            result[k] = value.clone();
        }
    }
    if let Some(files) = estimate["context_files"].as_array() {
        let mut entries = Vec::new();
        for file in files {
            let mut entry = json!({});
            for k in ["label", "path", "chars", "est_tokens", "loaded", "status"] {
                entry[k] = file[k].clone();
            }
            entries.push(entry);
        }
        result["context_files"] = Value::Array(entries);
    }
    if let Value::Object(gauge) = idle_gauge(&result, window) {
        for (k, v) in gauge {
            result[k] = v
        }
    }
    SessionContextBreakdownResult::MODEL
        .check(&result)
        .map_err(|_| AuthorityRefusal::new("invalid_context_breakdown"))?;
    Ok(result)
}

crate::native::inputs::fields! {
    Msg {
        role || "unknown",
    }
    Payload {
        context_max,
        context_source,
        context_used,
        estimated_total || 0,
    }
    Usage {
        context_estimated => false,
        context_max || 0,
        context_percent || 0,
        context_source,
        context_used || 0,
        model || "",
        usage,
    }
}
