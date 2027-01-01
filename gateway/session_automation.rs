//! Look up previously admitted completions on the resolved route owner.
use crate::persistence::authority::admissions::{AdmissionRecord, AdmissionRepository, ResultRow};
use serde_json::{json, Value};
pub fn completion_admission(
    repo: &impl AdmissionRepository,
    owner: &str,
    encoded_identity: &str,
) -> ResultRow<Option<AdmissionRecord>> {
    repo.admitting(owner, encoded_identity)
}
pub fn admission_display(payload: &Value) -> Value {
    let d = payload
        .get("local_automation_v1")
        .filter(|v| v.is_object())
        .unwrap_or(&payload["native_text_v1"]["automation"]);
    let Some(kind) = d["display_kind"]
        .as_str()
        .filter(|s| !s.is_empty() && *s != "plugin_card")
    else {
        return json!({});
    };
    let Some(text) = d["display_text"].as_str().filter(|s| !s.trim().is_empty()) else {
        return json!({});
    };
    let mut card = json!({"display_kind":kind,"display_text":text,"text":payload["text"].as_str().unwrap_or("")});
    if d["notification_category"] == "diagnostic" {
        card["notification_category"] = json!("diagnostic")
    }
    card
}

pub const ORDERED_ROUTE_WAKE_PRODUCERS: &[&str] = &["kanban-wake", "loop-tick"];

pub fn lookup_identity_origins(key: &str) -> Option<&'static str> {
    match key {
        "async_delegation" => Some("delegation_result"),
        "completion" | "watch_match" | "watch_disabled" | "heartbeat" => {
            Some("process_notification")
        }
        "kanban-wake" => Some("kanban_wake"),
        _ => None,
    }
}

pub fn identity_origin(descriptor: &Value) -> Option<&'static str> {
    let parts: Vec<Value> = serde_json::from_str(descriptor["identity"].as_str()?).ok()?;
    if parts.len() != 3 {
        return None;
    }
    let kind = parts[0].as_str()?;
    if kind == "heartbeat" && descriptor.get("tick").is_none() {
        return None;
    }
    lookup_identity_origins(kind)
}

crate::native::inputs::fields! {
    Event {
        automation_identities ["_automation_identities"],
        event_id,
        started_at,
    }
    Metadata {
        display_kind,
        display_text,
        heartbeat_tick,
        notification_category => "result",
        presentation => "user",
    }
    Payload {
        local_automation_v1,
        text || "",
    }
}

pub const DISPLAY_TEXT_LIMIT: usize = 2000;
pub const MAX_RESET_ANCESTORS: usize = 64;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Descriptor {
        display_kind,
        display_text,
        heartbeat,
        identities,
        identity,
        route,
    }
    Envelope {
        source || {},
    }
    Evt {
        omitted || 0,
        output || "",
        replaces ["_replaces"],
        type_field ["type"],
    }
}

crate::native::inputs::required! {
    Descriptor {
        heartbeat,
        identity,
        owner,
        route,
        target,
    }
    Envelope {
        automation,
        provenance,
        source,
    }
    Metadata {
        plugin_card,
        presentation,
    }
    Moved {
        request_id,
    }
    Payload {
        local_automation_v1,
        native_text_v1,
    }
    Row {
        payload,
        principal_id,
        request_id,
    }
    Tick {
        omitted,
        output,
    }
    Waiting {
        admission_id,
        payload,
        request_id,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Descriptor {
        tick ["tick"],
    }
    Envelope {
        automation ["automation"],
    }
    Metadata {
        display_kind ["display_kind"],
        display_text ["display_text"],
        plugin_card ["plugin_card"],
        presentation ["presentation"],
    }
    Provenance {
        relay ["relay"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Event {
        session_key || "",
    }
    Evt {
        session_id || "",
        session_key || "",
    }
    Prepared {
        refusal_permanent ["_refusal_permanent"],
        replaces ["_replaces"],
    }
}

crate::native::inputs::edits! {
    Source {
        pop_message_id remove ["message_id"] => null,
    }
}

crate::native::inputs::assign! {
    Card {
        set_notification_category ["notification_category"] => "diagnostic",
    }
    Descriptor {
        set_heartbeat ["heartbeat"],
        set_identities ["identities"],
        set_resumes_parent ["resumes_parent"] => true,
        set_wakes_parent ["wakes_parent"] => true,
    }
    Event {
        set_refusal_permanent ["_refusal_permanent"],
    }
}

crate::native::inputs::checks! {
    Descriptor {
        has_heartbeat ["heartbeat"] truthy,
        notification_category_is_diagnostic ["notification_category"] eq => "diagnostic",
    }
    Evt {
        has_replaces ["_replaces"] truthy,
        type_is_heartbeat ["type"] eq => "heartbeat",
        type_is_not_completion ["type"] ne => "completion",
    }
}
