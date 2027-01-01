//! Build internal wake requests only. The caller owns admission and persistence.
use super::session_automation::admission_display;
use crate::session_rules::display_kinds::INTERNAL_NOTIFICATION_DISPLAY_KIND;
use rusqlite::Connection;
use serde_json::{json, Value};

pub const WAKE_TURN_TIMEOUT_SECONDS: u64 = 600;
pub const RETRY_DELAYS_SECONDS: [u64; 3] = [2, 5, 10];
pub fn retry_delay(attempt: usize, reason: &str) -> Option<u64> {
    if matches!(
        reason,
        "not_found" | "invalid_params" | "permission_denied" | "profile_mismatch"
    ) {
        return None;
    }
    RETRY_DELAYS_SECONDS.get(attempt).copied()
}
pub fn session_owned_by_profile(
    db: &Connection,
    store_profile: &str,
    profile: &str,
    sid: &str,
) -> bool {
    !sid.is_empty()
        && !profile.is_empty()
        && store_profile == profile
        && db
            .query_row(
                "SELECT COALESCE(profile_name,?2)=?2 FROM sessions WHERE id=?1",
                [sid, profile],
                |row| row.get::<_, bool>(0),
            )
            .unwrap_or(false)
}
pub fn local_receipt(source: &Value, display: &str) -> Value {
    let line: String = display
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(200)
        .collect();
    if source["platform"] != "local" || line.is_empty() {
        return json!({});
    }
    json!({"display_kind":INTERNAL_NOTIFICATION_DISPLAY_KIND,"display_text":line})
}
pub struct Destination<'a> {
    pub db: &'a Connection,
    pub store_profile: &'a str,
    pub profile: &'a str,
    pub sid: &'a str,
    pub source: Option<&'a Value>,
    pub supports_push: bool,
    pub draining: bool,
}
pub fn deliver_wake(
    target: &Destination<'_>,
    text: &str,
    display: &str,
    category: &str,
    admit: impl FnOnce(&Value) -> Result<bool, &'static str>,
) -> Result<(), &'static str> {
    if target.draining {
        return Err("runtime_draining");
    }
    if text.trim().is_empty() || target.store_profile != target.profile || target.profile.is_empty()
    {
        return Err("invalid_params");
    }
    let mut payload = json!({"text":text,"turn_origin":"kanban_wake","internal":true,
        "notification_category":category,"profile":target.profile,"session_id":target.sid});
    if target.supports_push {
        let source = target
            .source
            .filter(|s| s.is_object())
            .ok_or("invalid_params")?;
        let platform = source["platform"].as_str().ok_or("invalid_params")?;
        if platform != "local"
            && !matches!(platform, "slack" | "a2a" | "teams" | "google_chat" | "line")
        {
            return Err("invalid_params");
        }
        let mut card = local_receipt(source, display);
        card["notification_category"] = json!(category);
        payload["source"] = source.clone();
        payload["local_automation_v1"] = card;
        payload["display"] = admission_display(&payload);
    } else if !session_owned_by_profile(target.db, target.store_profile, target.profile, target.sid)
    {
        return Err("not_found");
    }
    if admit(&payload)? {
        Ok(())
    } else {
        Err("not_accepted")
    }
}
pub fn delegation_display_metadata(event: &Value, warnings: bool) -> Value {
    let rows: Vec<_> = event["results"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|v| v.is_object())
        .collect();
    let count = rows.len().max(1);
    let failed = rows
        .iter()
        .filter(|r| matches!(r["status"].as_str(), Some("failed" | "error")))
        .count();
    let completed = rows
        .iter()
        .filter(|r| matches!(r["status"].as_str(), Some("completed" | "success")))
        .count();
    let mut meta = json!({"delegation_id":event["delegation_id"].as_str().unwrap_or(""),
        "task_count":count,"completed_count":if completed==0{count-failed}else{completed},"failed_count":failed});
    if event["task_failure_notice"] == true {
        let index = rows
            .first()
            .and_then(|r| r.get("task_index"))
            .map(|v| {
                v.as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| v.to_string())
            })
            .unwrap_or_default();
        meta["delivery_notice"] = json!(format!("task_failure:{index}"));
        meta["notification_category"] = json!("diagnostic");
        if !warnings {
            meta["presentation_suppressed"] = json!(true);
        }
    }
    if let Some(v) = ["total_duration_seconds", "duration_seconds"]
        .iter()
        .map(|k| &event[*k])
        .find(|v| v.is_number())
    {
        meta["duration_seconds"] = v.clone();
    }
    meta
}

pub const RECEIPT_CHARS: usize = 200;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Evt {
        delegation_id || "",
        duration_seconds,
        results,
        task_failure_notice,
        total_duration_seconds,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Evt {
        total_duration_seconds_or_duration_seconds ["total_duration_seconds", "duration_seconds"],
    }
}

crate::native::inputs::assign! {
    Extra {
        set_notification_category ["notification_category"],
        set_profile ["profile"],
    }
    Metadata {
        set_delivery_notice ["delivery_notice"],
        set_duration_seconds ["duration_seconds"],
        set_notification_category ["notification_category"] => "diagnostic",
        set_presentation_suppressed ["presentation_suppressed"] => true,
    }
}

crate::native::inputs::checks! {
    Evt {
        has_task_failure_notice ["task_failure_notice"] truthy,
    }
}
