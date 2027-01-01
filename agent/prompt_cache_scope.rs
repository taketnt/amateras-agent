//! Scope resolution using a caller-supplied snapshot. No database or provider lookups.
use super::session_source::session_source_for;
use serde_json::Value;
use sha2::{Digest, Sha256};

pub const FORK_SCOPE_SEPARATOR: &str = "::";
const DECLARED: &str = "gwk_";
const SIBLING: &str = "sub_";

pub(super) fn hostname(url: &str) -> String {
    let s = url.trim();
    let authority = s
        .split_once("://")
        .map_or(s, |(_, s)| s)
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default();
    let host = authority.rsplit('@').next().unwrap_or_default();
    host.split(':')
        .next()
        .unwrap_or_default()
        .trim_end_matches('.')
        .to_ascii_lowercase()
}
pub fn is_slot_keyed_cache_route(provider: &str, model: &str, base_url: &str) -> bool {
    let model = model.trim().to_ascii_lowercase();
    matches!(
        provider.trim().to_ascii_lowercase().as_str(),
        "xai" | "xai-oauth"
    ) || matches!(
        hostname(base_url).as_str(),
        "api.x.ai" | "cli-chat-proxy.grok.com"
    ) || model.starts_with("x-ai/grok-")
        || model.starts_with("xai/grok-")
}
pub fn is_fork_cache_scope(scope: &str) -> bool {
    scope.contains(FORK_SCOPE_SEPARATOR)
}
pub fn is_sibling_cache_scope(scope: &str) -> bool {
    scope.starts_with(SIBLING)
}
fn digest(prefix: &str, carrier: &str) -> String {
    let hash = format!("{:x}", Sha256::digest(carrier.as_bytes()));
    format!("{prefix}{}", &hash[..24])
}
pub fn sibling_cache_scope(parent_scope: &str) -> Option<String> {
    (!parent_scope.is_empty()).then(|| digest(SIBLING, parent_scope))
}
pub fn compression_lineage(lineage: &Value) -> Option<Vec<&str>> {
    let ids = lineage.as_array().filter(|a| !a.is_empty())?;
    ids.iter()
        .map(|v| v.as_str().filter(|s| !s.is_empty()))
        .collect()
}
/// Snapshot must belong to one authorized session. When a store is present,
/// fork status must be known and a failed generation read disables key sharing.
#[derive(Default)]
pub struct ScopeInput<'a> {
    pub session_id: &'a str,
    pub platform: Option<&'a str>,
    pub gateway_session_key: &'a str,
    pub inherited_scope: &'a str,
    pub inherited_conversation_id: &'a str,
    pub persist_disabled: bool,
    pub has_store: bool,
    pub is_fork_child: Option<bool>,
    pub row_source: &'a str,
    pub generation: Option<i64>,
    pub generation_read_failed: bool,
    pub lineage_root: Option<&'a str>,
    pub tool_rotation_root: Option<&'a str>,
    pub provider: &'a str,
    pub model: &'a str,
    pub base_url: &'a str,
    pub compression_count: u64,
    pub fork_tag: &'a str,
}
impl ScopeInput<'_> {
    fn root(&self) -> Option<&str> {
        self.lineage_root
            .filter(|s| self.has_store && !s.is_empty())
    }
    fn slot_keyed(&self) -> bool {
        is_slot_keyed_cache_route(self.provider, self.model, self.base_url)
    }
    fn tagged(&self, scope: &str) -> String {
        if !scope.is_empty()
            && !self.fork_tag.is_empty()
            && self.compression_count > 0
            && self.slot_keyed()
        {
            format!("{scope}{FORK_SCOPE_SEPARATOR}{}", self.fork_tag)
        } else {
            scope.to_owned()
        }
    }
}
pub fn conversation_id(input: &ScopeInput<'_>) -> String {
    if !input.inherited_conversation_id.is_empty() {
        return input.inherited_conversation_id.into();
    }
    if input.session_id.is_empty() {
        return String::new();
    }
    match input.root() {
        Some(root) if root == input.session_id => input
            .tool_rotation_root
            .filter(|s| !s.is_empty())
            .unwrap_or(root),
        Some(root) => root,
        None => input.session_id,
    }
    .into()
}
pub fn declared_conversation_scope(input: &ScopeInput<'_>, env: &Value) -> Option<String> {
    if input.inherited_scope.starts_with(DECLARED) {
        return Some(input.inherited_scope.into());
    }
    let key = input.gateway_session_key.trim();
    if key.is_empty() || input.persist_disabled {
        return None;
    }
    if input.has_store
        && (input.generation_read_failed
            || (!input.session_id.is_empty() && input.is_fork_child != Some(false)))
    {
        return None;
    }
    let source = if input.has_store && !input.row_source.trim().is_empty() {
        input.row_source.trim()
    } else {
        session_source_for(input.platform, env).trim()
    };
    let generation = input
        .generation
        .filter(|_| input.has_store)
        .map(|i| i.to_string())
        .unwrap_or_default();
    Some(digest(DECLARED, &format!("{source}|{key}|{generation}")))
}
pub fn resolve_prompt_cache_scope(input: &ScopeInput<'_>, env: &Value) -> String {
    let inherited = input.inherited_scope;
    if !(inherited.is_empty() || is_sibling_cache_scope(inherited) && input.slot_keyed()) {
        return input.tagged(inherited);
    }
    if input.session_id.is_empty() {
        return String::new();
    }
    let declared = declared_conversation_scope(input, env);
    input.tagged(
        declared
            .as_deref()
            .or_else(|| input.root())
            .unwrap_or(input.session_id),
    )
}
pub fn resolve_prompt_cache_scope_safe(input: &ScopeInput<'_>, env: &Value) -> Option<String> {
    let value = resolve_prompt_cache_scope(input, env);
    (!value.is_empty()).then_some(value)
}

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        source || "",
    }
}

crate::native::inputs::normalized! {
    Row {
        source_strip ["source"] trim true true => "",
    }
}
