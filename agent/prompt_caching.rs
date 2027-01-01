//! Pure prompt cache planning. Provider metadata and route policy are supplied locally.
use super::{
    prompt_cache_boundary::StablePrefixes, prompt_cache_scope::hostname,
    session_source::session_source_for,
};
use serde_json::{json, Value};

pub const AUTO_CACHE_TTL: &str = "auto";
pub const TTL_SECONDS: [(&str, u32); 4] =
    [("5m", 300), ("30m", 1800), ("1h", 3600), ("12h", 43200)];
pub fn auto_cache_ttl_for_source(source: &str) -> &'static str {
    match source.trim().to_ascii_lowercase().as_str() {
        "subagent" | "cron" | "oneshot" | "webhook" | "kanban" | "api" | "api_server" | "tool"
        | "batch" | "curator" | "a2a" | "msgraph_webhook" | "gateway_hygiene" => "5m",
        _ => "1h",
    }
}
pub fn auto_cache_ttl_for_agent(
    platform: Option<&str>,
    env: &Value,
    finite: Option<bool>,
    policy: &Value,
) -> &'static str {
    let finite = finite.unwrap_or_else(|| {
        policy["turn_v1"]["finite"]
            .as_bool()
            .unwrap_or(policy["source"] == "oneshot")
    });
    if finite {
        "5m"
    } else {
        auto_cache_ttl_for_source(session_source_for(platform, env))
    }
}
pub struct AutoTier {
    pub adaptive: bool,
    pub ttl: &'static str,
}
impl AutoTier {
    pub fn start(resolved: &str) -> Self {
        Self {
            adaptive: resolved == "1h",
            ttl: "5m",
        }
    }
    pub fn refresh(&mut self, resolved: &str, side_agent: bool) {
        if side_agent {
            return;
        }
        let upgraded = self.adaptive && self.ttl == "1h";
        *self = Self::start(resolved);
        if upgraded && self.adaptive {
            self.ttl = "1h"
        }
    }
}
pub fn envelope_tool_part_cache_markers_supported(provider: &str, base_url: &str) -> bool {
    !provider
        .trim()
        .split([':', '-', '_', '/'])
        .any(|s| s.eq_ignore_ascii_case("litellm"))
        && !hostname(base_url).split(['.', '-']).any(|s| s == "litellm")
}
pub fn is_qwen_model(model: &str) -> bool {
    model.to_ascii_lowercase().contains("qwen")
}
fn ceiling(value: &Value) -> Option<&'static str> {
    match value.as_str()? {
        "5m" => Some("5m"),
        "1h" => Some("1h"),
        _ => None,
    }
}
/// Profiles are keyed by local provider name. URL inference is supplied by the caller.
pub struct Route<'a> {
    pub provider: &'a str,
    pub inferred_provider: &'a str,
    pub profiles: &'a Value,
    pub config: &'a Value,
}
impl Route<'_> {
    fn names(&self) -> Vec<String> {
        let mut names = vec![];
        for name in [self.provider, self.inferred_provider] {
            let normalized = name.trim().to_ascii_lowercase();
            let alias = self.profiles[normalized.as_str()]["name"]
                .as_str()
                .unwrap_or_default();
            for s in [normalized.as_str(), alias] {
                if !s.is_empty() && !names.iter().any(|n: &String| n == s) {
                    names.push(s.to_string())
                }
            }
        }
        names
    }
    fn catalog(&self) -> bool {
        self.names()
            .iter()
            .any(|n| self.profiles[n.as_str()]["prompt_cache_markers_from_catalog"] == true)
    }
    pub fn route_ttl_ceiling(&self) -> Option<&'static str> {
        let overrides = &self.config["prompt_caching"]["route_ttl_ceilings"];
        let names = self.names();
        for n in &names {
            if let Some(v) = overrides.get(n.as_str()) {
                return ceiling(v);
            }
        }
        names
            .iter()
            .find_map(|n| ceiling(&self.profiles[n.as_str()]["prompt_cache_max_ttl"]))
    }
    pub fn declared_cache_spec(&self) -> Option<&str> {
        self.names().iter().find_map(|n| {
            self.profiles[n.as_str()]["prompt_cache_spec"]
                .as_str()
                .filter(|s| matches!(*s, "anthropic_spec" | "openai_spec"))
        })
    }
    /// The caller supplies a precomputed model capability, never credentials.
    pub fn learned_or_catalog_markers(
        &self,
        learned: Option<bool>,
        model: &str,
        capabilities: &Value,
    ) -> Option<bool> {
        learned.or_else(|| {
            if self.catalog() && !model.is_empty() {
                capabilities[model].as_bool()
            } else {
                None
            }
        })
    }
    pub fn effective_cache_ttl<'a>(&self, ttl: &'a str, model: &str, auto: bool) -> &'a str {
        if ttl != "1h" {
            return if ttl.is_empty() { "5m" } else { ttl };
        }
        let provider = self.provider.trim().to_ascii_lowercase();
        let short = match provider.as_str() {
            "bedrock" if auto => true,
            "opencode-go" => model
                .trim()
                .rsplit('/')
                .next()
                .is_some_and(|m| m.eq_ignore_ascii_case("minimax-m2.5")),
            _ if self.catalog() => false,
            "opencode" | "opencode-zen" | "alibaba" => true,
            _ => is_qwen_model(model),
        };
        if short || self.route_ttl_ceiling() == Some("5m") {
            "5m"
        } else {
            "1h"
        }
    }
}
pub struct PromptCachePlan {
    pub messages: Vec<Value>,
    pub tools: Vec<Value>,
}
pub struct Options<'a> {
    pub cache_ttl: &'a str,
    pub native_anthropic: bool,
    pub static_system_prefix: Option<&'a str>,
    pub direct_native_tool_cache: bool,
    pub tool_part_markers: bool,
    pub session_system_prompt: Option<&'a str>,
}
impl Default for Options<'_> {
    fn default() -> Self {
        Self {
            cache_ttl: "5m",
            native_anthropic: false,
            static_system_prefix: None,
            direct_native_tool_cache: false,
            tool_part_markers: true,
            session_system_prompt: None,
        }
    }
}
fn marked(v: &Value) -> bool {
    v.get("cache_control").is_some()
}
pub fn is_one_shot_request(messages: &[Value], tools: &[Value]) -> bool {
    if !tools.is_empty() {
        return false;
    }
    let mut users = 0;
    for m in messages {
        if marked(m)
            || m["content"]
                .as_array()
                .is_some_and(|parts| parts.iter().any(marked))
        {
            return false;
        }
        match m["role"].as_str() {
            Some("assistant" | "tool") => return false,
            Some("user") => users += 1,
            _ => {}
        }
    }
    users <= 1
}
fn unmark(v: &mut Value) {
    if let Some(m) = v.as_object_mut() {
        m.remove("cache_control");
    }
}
pub fn strip_anthropic_tool_cache_control(tools: &[Value]) -> Vec<Value> {
    let mut tools = tools.to_vec();
    tools.iter_mut().for_each(unmark);
    tools
}
pub fn strip_anthropic_cache_control(messages: &mut [Value], prefixes: &StablePrefixes) {
    for m in messages {
        unmark(m);
        let user = m["role"] == "user";
        let system = m["role"] == "system";
        let Some(parts) = m.get_mut("content").and_then(Value::as_array_mut) else {
            continue;
        };
        if parts.is_empty() {
            continue;
        }
        let first = marked(&parts[0]);
        let pair = user && parts.len() == 2;
        let split = pair && first && !marked(&parts[1]);
        parts.iter_mut().for_each(unmark);
        if !parts.iter().all(|p| {
            p["text"].is_string()
                && p.get("type").is_none_or(|v| v == "text")
                && p.as_object()
                    .is_some_and(|o| o.keys().all(|s| matches!(s.as_str(), "type" | "text")))
        }) {
            continue;
        }
        let joined: String = parts.iter().filter_map(|p| p["text"].as_str()).collect();
        if parts.len() == 1
            || (system && (parts.len() == 2 || (parts.len() == 3 && first)))
            || split
            || (pair
                && prefixes.find_stable_prefix(&joined).as_deref() == parts[0]["text"].as_str())
        {
            m["content"] = Value::String(joined);
        }
    }
}
pub fn count_cache_markers(messages: &[Value], tools: &[Value]) -> usize {
    messages
        .iter()
        .chain(tools)
        .chain(
            messages
                .iter()
                .flat_map(|m| m["content"].as_array().into_iter().flatten()),
        )
        .filter(|v| marked(v))
        .count()
}
fn text(s: &str, marker: Option<&Value>) -> Value {
    let mut p = json!({"type":"text","text":s});
    if let Some(marker) = marker {
        p["cache_control"] = marker.clone()
    }
    p
}
fn scaffold(m: &Value, prefixes: &StablePrefixes, marker: Option<&Value>) -> Option<Value> {
    if m["role"] != "user" {
        return None;
    }
    let content = m["content"].as_str()?;
    let prefix = prefixes.find_stable_prefix(content)?;
    Some(json!([
        text(&prefix, marker),
        text(&content[prefix.len()..], None)
    ]))
}
fn can_carry(m: &Value, native: bool, tool_parts: bool) -> bool {
    if !m.is_object() {
        return false;
    }
    if native {
        return true;
    }
    if m["role"] == "tool" && !tool_parts {
        return false;
    }
    m["content"].as_str().is_some_and(|s| !s.is_empty())
        || m["content"]
            .as_array()
            .and_then(|a| a.last())
            .is_some_and(Value::is_object)
}
fn mark(m: &mut Value, marker: &Value, native: bool, prefixes: &StablePrefixes) {
    let tool = m["role"] == "tool";
    if native && tool || m["content"].is_null() || m["content"] == "" {
        if native || (!tool && m["role"] != "assistant") {
            m["cache_control"] = marker.clone()
        }
    } else if let Some(s) = m["content"].as_str() {
        m["content"] =
            scaffold(m, prefixes, Some(marker)).unwrap_or_else(|| json!([text(s, Some(marker))]));
    } else if let Some(last) = m["content"]
        .as_array_mut()
        .and_then(|a| a.last_mut())
        .filter(|p| p.is_object())
    {
        last["cache_control"] = marker.clone();
    }
}
fn mark_system(
    m: &mut Value,
    marker: &Value,
    options: &Options<'_>,
    direct: bool,
    session_end: bool,
    prefixes: &StablePrefixes,
) -> usize {
    let content = m["content"].as_str();
    if let Some((s, prefix)) = content
        .zip(options.static_system_prefix)
        .filter(|(s, p)| !p.is_empty() && s.starts_with(*p))
    {
        let suffix = &s[prefix.len()..];
        if !direct {
            if let Some(session) = options.session_system_prompt.filter(|s0| {
                s.starts_with(*s0)
                    && s0.starts_with(prefix)
                    && !s0[prefix.len()..].trim().is_empty()
                    && !s[s0.len()..].trim().is_empty()
            }) {
                m["content"] = json!([
                    text(prefix, Some(marker)),
                    text(&session[prefix.len()..], session_end.then_some(marker)),
                    text(&s[session.len()..], Some(marker))
                ]);
                return if session_end { 3 } else { 2 };
            }
        }
        if !suffix.trim().is_empty() {
            m["content"] = json!([
                text(prefix, Some(marker)),
                text(suffix, (!direct).then_some(marker))
            ]);
            return if direct { 1 } else { 2 };
        }
    } else if direct {
        return 0;
    }
    mark(m, marker, direct || options.native_anthropic, prefixes);
    1
}
pub fn completed_transaction_endpoint_indexes(messages: &[Value], native: bool) -> Vec<usize> {
    let mut indexes = Vec::new();
    let mut i = 0;
    while i < messages.len() {
        let m = &messages[i];
        if !m.is_object() || m["role"] == "system" {
            i += 1;
            continue;
        }
        let assistant = m["role"] == "assistant";
        if assistant && m["tool_calls"].as_array().is_some_and(|a| !a.is_empty()) {
            i += 1;
            let first = i;
            while i < messages.len() && messages[i]["role"] == "tool" {
                i += 1
            }
            if i > first && can_carry(&messages[i - 1], native, true) {
                indexes.push(i - 1)
            }
            continue;
        }
        let open = m["role"] == "user" && i + 1 < messages.len()
            || assistant && (m["content"].is_null() || m["content"] == "");
        if m["role"] != "tool" && !open && can_carry(m, native, true) {
            indexes.push(i)
        }
        i += 1;
    }
    indexes
}
pub fn build_prompt_cache_plan(
    messages: &[Value],
    tools: &[Value],
    options: &Options<'_>,
    prefixes: &StablePrefixes,
) -> PromptCachePlan {
    plan_owned(messages.to_vec(), tools.to_vec(), options, prefixes)
}

pub(super) fn plan_owned(
    mut messages: Vec<Value>,
    mut tools: Vec<Value>,
    options: &Options<'_>,
    prefixes: &StablePrefixes,
) -> PromptCachePlan {
    tools.iter_mut().for_each(unmark);
    strip_anthropic_cache_control(&mut messages, prefixes);
    let marker = if options.cache_ttl == "1h" {
        json!({"type":"ephemeral","ttl":"1h"})
    } else {
        json!({"type":"ephemeral"})
    };
    let direct = options.direct_native_tool_cache && tools.last().is_some_and(Value::is_object);
    let indexes: Vec<usize> = if direct {
        if let Some(last) = tools.last_mut() {
            last["cache_control"] = marker.clone()
        }
        completed_transaction_endpoint_indexes(&messages, true)
    } else {
        messages
            .iter()
            .enumerate()
            .filter(|(_, m)| {
                m["role"] != "system"
                    && can_carry(m, options.native_anthropic, options.tool_part_markers)
            })
            .map(|(i, _)| i)
            .collect()
    };
    let used = if let Some(first) = messages.first_mut().filter(|m| m["role"] == "system") {
        mark_system(first, &marker, options, direct, indexes.len() < 2, prefixes)
    } else {
        0
    };
    let limit = if direct { 2 } else { 4 - used };
    for &i in &indexes[indexes.len().saturating_sub(limit)..] {
        mark(
            &mut messages[i],
            &marker,
            direct || options.native_anthropic,
            prefixes,
        )
    }
    for m in &mut messages {
        if let Some(parts) = scaffold(m, prefixes, None) {
            m["content"] = parts
        }
    }
    PromptCachePlan { messages, tools }
}
pub fn apply_anthropic_cache_control(
    messages: &[Value],
    options: &Options<'_>,
    prefixes: &StablePrefixes,
) -> Vec<Value> {
    build_prompt_cache_plan(messages, &[], options, prefixes).messages
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    PromptCachePlan {
        messages,
        tools,
    }
}

crate::native::inputs::fields! {
    Message {
        content,
        role,
        tool_calls,
    }
    Msg {
        content,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Part {
        text,
        type_field ["type"] => "text",
    }
    Row {
        pricing,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Section {
        route_ttl_ceilings,
    }
}

crate::native::inputs::required! {
    Part {
        text,
    }
    Row {
        pricing,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Item {
        cache_control ["cache_control"],
    }
    Msg {
        cache_control ["cache_control"],
    }
    Part {
        cache_control ["cache_control"],
    }
}

crate::native::inputs::edits! {
    Msg {
        pop_cache_control remove ["cache_control"] => null,
    }
    Tool {
        pop_cache_control remove ["cache_control"] => null,
    }
}

crate::native::inputs::assign! {
    Message {
        set_content ["content"],
    }
    Msg {
        set_cache_control ["cache_control"],
        set_content ["content"],
    }
    Part {
        set_cache_control ["cache_control"],
    }
}

crate::native::inputs::checks! {
    Message {
        role_is_system ["role"] eq => "system",
    }
    Msg {
        role_is_not_user ["role"] ne => "user",
        role_is_tool ["role"] eq => "tool",
    }
}
