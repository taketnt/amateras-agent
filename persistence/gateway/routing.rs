//! Scoped routing and recovery of stored session routes.
use crate::persistence::{
    conversation::sessions::SessionRecord,
    core::{
        artifacts::SessionArtifacts,
        errors::PersistenceError,
        identity::{JsonValue, SessionId},
    },
};
use std::collections::{BTreeMap, BTreeSet};
pub type Object = serde_json::Map<String, JsonValue>;
pub type RoutingResult<T> = Result<T, PersistenceError>;
/// The row `latest_session_for_peer` picked: the full session row and whether it has messages (a
/// non-zero `message_count` or any stored message).
#[derive(Clone, PartialEq, Debug)]
pub struct RecoveredPeerSession {
    pub session: SessionRecord,
    pub has_messages: bool,
}
/// One message-bearing session without a `session_key`.
#[derive(Clone, PartialEq, Debug)]
pub struct OrphanReport {
    pub orphan_id: SessionId,
    pub source: Option<String>,
    pub message_count: i64,
    pub started_at: Option<f64>,
    pub last_active: Option<f64>,
    pub donor_id: Option<SessionId>,
    pub session_key: Option<String>,
    pub evidence: String,
    pub adoptable: bool,
    pub reason: String,
}
/// One keyed, still-open session with no evidence of a single turn.
#[derive(Clone, PartialEq, Debug)]
pub struct NeverActiveSession {
    pub session_id: SessionId,
    pub session_key: String,
    pub source: Option<String>,
    pub chat_id: Option<String>,
    pub chat_type: Option<String>,
    pub user_id: Option<String>,
    pub started_at: f64,
}
/// Outcome of `prune_never_active`: `deleted_ids` are the sorted candidate ids the prune did not
/// keep; `removed_ids` are the sorted ids of every session the prune removed, the delegate
/// children its delete cascades to included.
#[derive(Clone, PartialEq, Debug)]
pub struct NeverActivePrune {
    pub sessions_deleted: i64,
    pub routing_entries_deleted: i64,
    pub sessions_skipped: i64,
    pub deleted_ids: Vec<SessionId>,
    pub removed_ids: Vec<SessionId>,
}
/// The persisted runtime route of a session as `gateway_runtime` projects it; every field `None`
/// means nothing is stored and resume uses ambient config.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct GatewayRuntime {
    pub provider: Option<String>,
    pub base_url: Option<String>,
    pub api_mode: Option<String>,
}
pub struct RecordSessionPeerRequest<'a> {
    pub session_id: &'a str,
    pub source: &'a str,
    pub user_id: Option<&'a str>,
    pub session_key: Option<&'a str>,
    pub chat_id: Option<&'a str>,
    pub chat_type: Option<&'a str>,
    pub thread_id: Option<&'a str>,
    pub display_name: Option<&'a str>,
    pub origin_json: Option<&'a str>,
    pub include_compression_ancestors: bool,
    pub messaging_lane: bool,
    pub transport_profile: Option<&'a str>,
}
pub trait RoutingRepository {
    /// Insert or replace the entry under `session_key` in `routing_scope`.
    fn upsert_routing_entry(
        &self,
        session_key: &str,
        entry_json: &str,
        routing_scope: &str,
    ) -> RoutingResult<()>;
    /// Replace `routing_scope`'s whole index with `entries` in one write (keys absent from `entries`
    /// go; other routing scopes are untouched).
    fn replace_routing_entries(
        &self,
        entries: &BTreeMap<String, String>,
        routing_scope: &str,
    ) -> RoutingResult<BTreeSet<String>>;
    /// Fence the routes of `session_ids`, retired in the profile whose routing keys use the
    /// `agent:<namespace>:` slot, and drop them, in one write.
    fn fence_retired_routes(
        &self,
        session_ids: &[String],
        namespace: &str,
        expiring: &[String],
    ) -> RoutingResult<()>;
    /// Stamp the routing peer on the session row: `source` and the five routing columns are replaced
    /// (`None` stores null); `display_name`, `origin_json` and `transport_profile` replace only when
    /// given.
    fn record_session_peer(&self, request: RecordSessionPeerRequest<'_>) -> RoutingResult<()>;
    /// Give `orphan_id` the routing identity of `donor_id` and retire the donor in one write.
    fn adopt_orphan(&self, orphan_id: &str, donor_id: &str) -> RoutingResult<bool>;
    fn prune_never_active(
        &self,
        older_than_days: f64,
        artifacts: Option<&SessionArtifacts>,
        media_root: &str,
    ) -> RoutingResult<NeverActivePrune>;
    /// Drop every routing entry, in any routing scope, whose entry names one of `session_ids`, in one
    /// write; returns how many were dropped.
    fn sweep_routing_entries_for_sessions(&self, session_ids: &[String]) -> RoutingResult<i64>;
    /// Whether a routing save must skip this entry, judged against the profile the route belongs to:
    /// this store's own retirement marker of the entry's `$.session_id` for a `main` route, or a route
    /// fence for the key's namespace that has not aged out (a `main` fence only while this store holds
    /// no session of that id).
    fn route_retired(&self, session_key: &str, entry_json: &str) -> RoutingResult<bool>;
    /// `routing_scope`'s index as `{session_key: entry_json}`, the text as stored.
    fn load_routing_entries(&self, routing_scope: &str) -> RoutingResult<BTreeMap<String, String>>;
    /// The parsed entry, in any routing scope, whose `session_id` is the given id, or `None`;
    /// malformed or non-object entries are skipped and the first match wins.
    fn routing_entry_for_session(&self, session_id: &str) -> RoutingResult<Option<Object>>;
    /// The latest recoverable session of a routing peer, one read; an empty `session_key` reads
    /// `None`.
    fn latest_session_for_peer(
        &self,
        source: &str,
        user_id: Option<&str>,
        session_key: Option<&str>,
        chat_id: Option<&str>,
        chat_type: Option<&str>,
        thread_id: Option<&str>,
    ) -> RoutingResult<Option<RecoveredPeerSession>>;
    /// The newest open keyed session whose `source` equals `platform` under ASCII case folding and
    /// whose `chat_id` equals `chat_id` (with `thread_id`: its empty-string-equal thread too), or
    /// `None`.
    fn session_for_origin(
        &self,
        platform: &str,
        chat_id: &str,
        thread_id: Option<&str>,
        user_id: Option<&str>,
    ) -> RoutingResult<Option<String>>;
    /// Every message-bearing session without a `session_key` that is no branch, delegate or `tool`
    /// row, oldest `started_at` first, one read.
    fn orphaned_sessions(&self, max_gap_s: Option<f64>) -> RoutingResult<Vec<OrphanReport>>;
    /// Keyed, still-open rows started more than `older_than_days` ago with no title, no activity
    /// stamp, zero message, tool-call, API-call and token counters, no stored message, not pinned and
    /// not archived, ordered by `started_at`.
    fn never_active_keyed_sessions(
        &self,
        older_than_days: f64,
    ) -> RoutingResult<Vec<NeverActiveSession>>;
}

pub const PEER_RESET_END_REASONS: &[&str] = &[
    "session_reset",
    "session_switch",
    "idle",
    "daily",
    "suspended",
    "resume_pending_expired",
];
pub const END_REASON_SUPERSEDED_BY_REPAIR: &str = "superseded_by_repair";
pub const ORPHAN_ADOPTION_MAX_GAP_S: f64 = 900.0;
pub const BARE_BILLING_PROVIDERS: &[&str] = &["auto", "custom"];

pub fn route_namespace(session_key: Option<&str>) -> &str {
    session_key
        .and_then(|s| s.strip_prefix("agent:"))
        .and_then(|s| s.split_once(':'))
        .map(|(ns, _)| ns)
        .filter(|s| !s.is_empty())
        .unwrap_or("main")
}
impl GatewayRuntime {
    pub fn is_empty(&self) -> bool {
        self.provider.is_none() && self.base_url.is_none() && self.api_mode.is_none()
    }
}
fn truthy(v: &JsonValue) -> bool {
    match v {
        JsonValue::Null => false,
        JsonValue::Bool(b) => *b,
        JsonValue::Number(n) => n.as_f64() != Some(0.0),
        JsonValue::String(s) => !s.is_empty(),
        JsonValue::Object(o) => !o.is_empty(),
        JsonValue::Array(a) => !a.is_empty(),
    }
}
fn route(raw: &Object, keep_falsy: bool) -> GatewayRuntime {
    let get = |key: &str| {
        raw.get(key)
            .and_then(JsonValue::as_str)
            .filter(|s| keep_falsy || !s.is_empty())
            .map(str::to_owned)
    };
    GatewayRuntime {
        provider: get("provider"),
        base_url: get("base_url"),
        api_mode: get("api_mode"),
    }
}

/// Read stored routing metadata only. Never open the stored endpoint.
pub fn gateway_runtime(
    model_config: Option<&Object>,
    billing_provider: Option<&str>,
    billing_base_url: Option<&str>,
) -> GatewayRuntime {
    let empty = Object::new();
    let raw = model_config.unwrap_or(&empty);
    let nested = raw.get("gateway_runtime").and_then(JsonValue::as_object);
    if let Some(obj) = nested.filter(|o| o.get("provider").is_some_and(truthy)) {
        return route(obj, true);
    }
    let mut top = Object::new();
    for key in ["provider", "base_url", "api_mode"] {
        if let Some(v) = raw.get(key).filter(|v| truthy(v)) {
            top.insert(key.into(), v.clone());
        }
    }
    if !top.contains_key("provider") {
        let provider = billing_provider.unwrap_or_default().trim();
        let lower = provider.to_ascii_lowercase();
        if !provider.is_empty() && !BARE_BILLING_PROVIDERS.contains(&lower.as_str()) {
            top.insert("provider".into(), provider.into());
        } else if lower == "custom" {
            let url = billing_base_url.unwrap_or_default().trim();
            if !url.is_empty() {
                top.entry("base_url").or_insert_with(|| url.into());
                top.insert("provider".into(), "custom".into());
            }
        }
    }
    if !top.is_empty() {
        route(&top, false)
    } else {
        nested.map(|obj| route(obj, true)).unwrap_or_default()
    }
}

fn model_name(obj: &Object) -> String {
    match obj.get("model").filter(|v| truthy(v)) {
        Some(JsonValue::String(s)) => s.trim().into(),
        Some(JsonValue::Bool(true)) => "True".into(),
        Some(other) => other.to_string(),
        None => String::new(),
    }
}
/// Pair a resumed model with its stored route. A fallback call can update the
/// accounting columns without changing the model chosen by the user.
pub fn resume_route(
    model_config: Option<&JsonValue>,
    model: Option<&str>,
    billing_provider: Option<&str>,
    billing_base_url: Option<&str>,
) -> (String, GatewayRuntime) {
    let parsed = model_config
        .and_then(JsonValue::as_str)
        .and_then(|s| serde_json::from_str::<JsonValue>(s).ok());
    let empty = Object::new();
    let config = parsed
        .as_ref()
        .or(model_config)
        .and_then(JsonValue::as_object)
        .unwrap_or(&empty);
    let column = model.unwrap_or_default().trim();
    let picked = model_name(config);
    let nested = config
        .get("gateway_runtime")
        .and_then(JsonValue::as_object)
        .filter(|o| o.get("provider").is_some_and(truthy));
    let locked = config
        .get("browser_model_lock")
        .and_then(JsonValue::as_object)
        .is_some_and(|o| o.get("confirmed").is_some_and(truthy) && model_name(o) == column);
    let stamp = nested.map(model_name).unwrap_or_default();
    let chosen = if !stamp.is_empty() {
        stamp
    } else if picked.is_empty() || (!column.is_empty() && (nested.is_some() || locked)) {
        column.into()
    } else {
        picked
    };
    let route = if chosen == column {
        gateway_runtime(Some(config), billing_provider, billing_base_url)
    } else {
        gateway_runtime(Some(config), None, None)
    };
    (chosen, route)
}

crate::hermes_cli::config::readers! {
    Config {
        model,
        gateway_runtime,
        browser_model_lock,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    OrphanReport {
        orphan_id [one SessionId],
        source,
        message_count,
        started_at,
        last_active,
        donor_id [optional SessionId],
        session_key,
        evidence,
        adoptable,
        reason,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    NeverActiveSession {
        session_id [one SessionId],
        session_key,
        source,
        chat_id,
        chat_type,
        user_id,
        started_at,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    NeverActivePrune {
        sessions_deleted,
        routing_entries_deleted,
        sessions_skipped,
        deleted_ids [many SessionId],
        removed_ids [many SessionId],
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    GatewayRuntime {
        provider => null,
        base_url => null,
        api_mode => null,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Config {
        model || "",
    }
    Raw {
        gateway_runtime,
    }
    Runtime {
        provider,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        browser_model_lock,
        gateway_runtime,
    }
    Lock {
        confirmed,
        model || "",
    }
    Nested {
        model || "",
        provider,
    }
    TopLevel {
        provider,
    }
}

crate::native::inputs::assign! {
    TopLevel {
        set_provider ["provider"] => "custom",
    }
}

crate::native::inputs::normalized! {
    Config {
        model_strip ["model"] trim true true => "",
    }
    Lock {
        model_strip ["model"] trim true true => "",
    }
    Nested {
        model_strip ["model"] trim true true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn namespace_requires_both_separators() {
        for key in [
            None,
            Some("agent:"),
            Some("agent::id"),
            Some("agent:other"),
            Some("other:ns:id"),
        ] {
            assert_eq!(route_namespace(key), "main")
        }
        assert_eq!(route_namespace(Some("agent:main~:x")), "main~");
    }
    #[test]
    fn nested_record_wins_as_a_whole() {
        let config = json!({"gateway_runtime":{"model":"saved","provider":"p","api_mode":""},"model":"base","base_url":"unrelated"});
        let (model, route) = resume_route(Some(&config), Some("fallback"), Some("other"), None);
        assert_eq!(model, "saved");
        assert_eq!(
            route,
            GatewayRuntime {
                provider: Some("p".into()),
                base_url: None,
                api_mode: Some(String::new())
            }
        );
    }
    #[test]
    fn accounting_fallback_must_not_leak_across_models() {
        let config = json!(r#"{"model":"chosen"}"#);
        let (model, route) = resume_route(
            Some(&config),
            Some("fallback"),
            Some("custom"),
            Some("other"),
        );
        assert_eq!(model, "chosen");
        assert!(route.is_empty());
        let config =
            json!({"model":"chosen","browser_model_lock":{"confirmed":true,"model":"fallback"}});
        let (model, route) = resume_route(
            Some(&config),
            Some("fallback"),
            Some(" CUSTOM "),
            Some(" saved "),
        );
        assert_eq!(model, "fallback");
        assert_eq!(route.base_url.as_deref(), Some("saved"));
        assert_eq!(route.provider.as_deref(), Some("custom"));
        assert!(
            resume_route(Some(&json!("bad json")), None, Some("auto"), None)
                .1
                .is_empty()
        );
    }
}
