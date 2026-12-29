//! Shared admission identities, retry rules, and reserved surface names.
use crate::persistence::core::{canonical::canonical_dumps, identity::JsonValue};
use std::collections::HashSet;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnerRule {
    pub host_subject: String,
    pub login_providers: HashSet<String>,
    pub messaging_labels: HashSet<String>,
}
use serde_json::json;
use sha2::{Digest, Sha256};

pub const ADMISSION_QUEUE_MAX: usize = 32;
pub const ADMITTED_REQUEST_CONFLICT: [(&str, &str); 2] = [
    ("field", "request_id"),
    (
        "detail",
        "this request id was already admitted with another payload",
    ),
];
pub const STEERING: &str = "steering";
pub const CRON_PRINCIPAL_ID: &str = "cron-owner";
pub const CRON_REQUEST_PREFIX: &str = "cron:";
pub const LEGACY_LOCAL_SOURCES: [&str; 7] =
    ["cli", "tui", "gui", "desktop", "oneshot", "tool", "acp"];
pub const LEGACY_CREATION_SOURCES: [(&str, &str); 1] = [("desktop", "gui")];
pub const NOT_CLIENT_LABELS: [&str; 15] = [
    "cron",
    "subagent",
    "kanban",
    "bot_room",
    "a2a",
    "webhook",
    "api_server",
    "import",
    "recovered",
    "curator",
    "batch",
    "homeassistant",
    "webui",
    "local",
    "unknown",
];
pub const RETRY_HORIZON_S: u64 = 7 * 86400;
pub const REPLY_SURFACES: [&str; 3] = ["desktop", "cli", "tui"];

pub fn admission_fingerprint(canonical_target: &str, payload: &JsonValue) -> String {
    let encoded = canonical_dumps(&json!({"target":canonical_target,"payload":payload}));
    format!("{:x}", Sha256::digest(encoded.as_bytes()))
}

/// Omit negotiated reply metadata only. Live voice and HUD intent stay in the digest.
pub fn retry_input(payload: &JsonValue) -> JsonValue {
    let mut result = payload.clone();
    let Some(object) = result.as_object_mut() else {
        return result;
    };
    let Some(surface) = object
        .get_mut("surface_v1")
        .and_then(JsonValue::as_object_mut)
    else {
        return result;
    };
    if surface.is_empty() {
        return result;
    }
    surface.remove("client");
    surface.remove("hud_origin");
    if surface
        .get("surface")
        .and_then(JsonValue::as_str)
        .is_some_and(|s| REPLY_SURFACES.contains(&s))
    {
        surface.remove("surface");
    }
    if surface.is_empty() {
        object.remove("surface_v1");
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digest_uses_utf8_and_canonical_key_order() {
        assert_eq!(
            admission_fingerprint("先", &json!({"a":"😀"})),
            "28bea21235873c96c4c92261bb03c6ee1771d26f2def5316bf8dbcc019e29a46"
        );
    }

    #[test]
    fn retry_preserves_intent_and_does_not_mutate_receipt() {
        let saved =
            json!({"surface_v1":{"client":"a","hud_origin":"b","surface":"tui"},"prompt":"text"});
        assert_eq!(retry_input(&saved), json!({"prompt":"text"}));
        assert_eq!(saved["surface_v1"]["client"], "a");
        let live = json!({"surface_v1":{"client":"x","surface":"hud","voice":true}});
        assert_eq!(
            retry_input(&live),
            json!({"surface_v1":{"surface":"hud","voice":true}})
        );
        for value in [
            json!(false),
            json!({"surface_v1":{}}),
            json!({"surface_v1":1}),
        ] {
            assert_eq!(retry_input(&value), value);
        }
    }
}
