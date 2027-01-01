//! Cache ownership is per profile. Eviction returns resources for explicit host cleanup.
use super::{
    agent_cache_pressure::{
        plan_pressure_evictions, resolve_agent_cache_bounds, transcript_persistence_caught_up,
        AgentCacheBounds,
    },
    session_prompt_pin::{get_prompt_pin, sanitize_prompt_pin, PROMPT_PIN_VERSION},
    session_state::SessionState,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::VecDeque;

pub const MAX_SIZE: usize = 128;
pub const IDLE_TTL_SECONDS: f64 = 3600.;
fn digest(v: &Value) -> String {
    format!("{:x}", Sha256::digest(v.to_string().as_bytes()))[..16].to_string()
}

pub fn cache_config(
    config: &Value,
    defaults: &Value,
    registry_generation: u64,
    memory_identity: &Value,
) -> Value {
    let mut out =
        json!({"tools.registry_generation":registry_generation,"memory.identity":memory_identity});
    for (section,keys) in [
        ("model","context_length"),("agent","disabled_toolsets"),("memory","provider"),
        ("checkpoints","enabled max_snapshots max_total_size_mb max_file_size_mb"),
        ("compression","enabled progress_notices threshold model_thresholds threshold_tokens codex_gpt55_autoraise codex_app_server_auto codex_responses_native codex_responses_compact_threshold checkpoint_required target_ratio tail_mode protect_last_n proactive_prune_tokens proactive_prune_min_result_chars proactive_prune_min_reclaim_tokens min_tail_user_messages")
    ]{
        for key in keys.split_whitespace(){
            let value=if section=="checkpoints" && key=="enabled" && config[section].is_boolean(){&config[section]}
                else{config[section].get(key).unwrap_or(&defaults[section][key])};
            out[format!("{section}.{key}")]=value.clone();
        }
    }
    out
}
/// The credential version is an opaque rotation identifier, never the key itself.
pub fn config_signature(
    (model, runtime): (&str, &Value),
    toolsets: &[String],
    prompt: &str,
    keys: &Value,
    source: &Value,
    skip_context: bool,
    credential_version: &str,
) -> String {
    let mut tools = toolsets.to_vec();
    tools.sort();
    digest(&json!([
        model,
        credential_version,
        runtime["base_url"],
        runtime["provider"],
        runtime["requested_provider"],
        runtime["api_mode"],
        runtime["capabilities"],
        tools,
        prompt,
        keys,
        source["user_id"],
        source["user_id_alt"],
        skip_context
    ]))
}
pub fn ephemeral_key(
    source: &Value,
    shared: bool,
    slack_tools: bool,
    home: &str,
    redact_pii: bool,
) -> String {
    digest(&json!([
        source["platform"],
        source["chat_id"],
        source["thread_id"],
        source["chat_type"],
        source["chat_name"],
        source["chat_topic"],
        source["user_name"],
        source["user_id"],
        source["profile"],
        shared,
        source["platform"] == "slack" && slack_tools,
        home,
        redact_pii
    ]))
}
pub fn restore_prompt_pin(state: &mut SessionState, entry: &Value, sid: &str) -> bool {
    let Some(pin) = get_prompt_pin(entry, Some(sid)) else {
        return false;
    };
    state.conversation.ephemeral_pin = Some(vec![
        pin["context_key"].clone(),
        pin["context_prompt"].clone(),
        pin["redact_pii"].clone(),
    ]);
    state.conversation.channel_pin = Some((
        pin["channel_prompt"].as_str().map(str::to_owned),
        pin["parent_chat_id"].as_str().map(str::to_owned),
    ));
    true
}
pub fn prompt_pin(state: &SessionState) -> Option<Value> {
    let p = state.conversation.ephemeral_pin.as_ref()?;
    let (channel, parent) = state.conversation.channel_pin.clone().unwrap_or_default();
    sanitize_prompt_pin(
        &json!({"version":PROMPT_PIN_VERSION,"context_key":p.first()?,"context_prompt":p.get(1)?,
        "redact_pii":p.get(2)?,"channel_prompt":channel,"parent_chat_id":parent}),
    )
}
pub fn one_turn_override(state: &mut SessionState, settings: Value) {
    let c = &mut state.conversation;
    if c.one_turn_restore.is_none() {
        c.one_turn_restore = Some(json!({"override":c.model_override}));
    }
    c.model_override = Some(settings);
}
pub fn apply_override(state: &SessionState, model: &mut String, runtime: &mut Value) {
    let Some(v) = &state.conversation.model_override else {
        return;
    };
    if let Some(m) = v["model"].as_str().filter(|s| !s.is_empty()) {
        *model = m.into();
    }
    if !runtime.is_object() {
        return;
    }
    for key in [
        "provider",
        "requested_provider",
        "base_url",
        "api_mode",
        "capabilities",
        "max_tokens",
        "request_overrides",
    ] {
        if !v[key].is_null() || (key == "request_overrides" && v.get(key).is_some()) {
            runtime[key] = v[key].clone();
        }
    }
}
pub fn next_generation(state: &mut SessionState) -> Option<u64> {
    let next = state.persistent.run_generation.checked_add(1)?;
    state.persistent.run_generation = next;
    Some(next)
}
pub fn release_turn(
    state: &mut SessionState,
    generation: u64,
    release: impl FnOnce(&Value) -> bool,
) -> bool {
    if let Some(token) = state.turn.lease_tokens.get(&generation) {
        if !release(token) {
            return false;
        }
        state.turn.lease_tokens.remove(&generation);
    }
    if generation != state.persistent.run_generation {
        return false;
    }
    state.turn.clear();
    true
}
pub fn clear_boundary(state: &mut SessionState) {
    state.conversation.clear();
    state.persistent.approvals = None;
    state.persistent.pending_command_text = None;
    state.persistent.native_image_paths.clear();
    state.persistent.native_media.clear();
}
pub struct Entry<T> {
    pub key: String,
    pub session_id: String,
    pub signature: String,
    pub agent: T,
    pub running: bool,
    pub activity: Option<f64>,
    pub persistence_current: bool,
    pub message_count: usize,
}
impl<T> Entry<T> {
    pub fn note_persistence(&mut self, messages: &Value, flushed: &Value) {
        self.persistence_current = transcript_persistence_caught_up(messages, flushed);
        if self.persistence_current {
            self.message_count = messages.as_array().map_or(0, Vec::len);
        }
    }
}
pub struct Cache<T> {
    entries: VecDeque<Entry<T>>,
    bounds: AgentCacheBounds,
}
impl<T> Cache<T> {
    pub fn new(config: &Value) -> Self {
        Self {
            entries: VecDeque::new(),
            bounds: resolve_agent_cache_bounds(config),
        }
    }
    pub fn entries(&self) -> impl Iterator<Item = &Entry<T>> {
        self.entries.iter()
    }
    pub fn acquire(&mut self, key: &str, sid: &str, sig: &str) -> Option<&mut T> {
        let pos = self.entries.iter().position(|e| {
            e.key == key && e.session_id == sid && e.signature == sig && !e.running
        })?;
        let mut item = self.entries.remove(pos)?;
        item.running = true;
        self.entries.push_back(item);
        Some(&mut self.entries.back_mut()?.agent)
    }
    pub fn finish(&mut self, key: &str, sid: &str, now: f64) -> bool {
        let Some(e) = self
            .entries
            .iter_mut()
            .find(|e| e.key == key && e.session_id == sid)
        else {
            return false;
        };
        e.running = false;
        e.activity = Some(now);
        true
    }
    pub fn evict(&mut self, key: &str) -> Option<Entry<T>> {
        let pos = self
            .entries
            .iter()
            .position(|e| e.key == key && !e.running)?;
        self.entries.remove(pos)
    }
    pub fn restore_one_turn(&mut self, key: &str, state: &mut SessionState) -> Option<Entry<T>> {
        let prior = state.conversation.one_turn_restore.take()?;
        state.conversation.model_override = prior["override"]
            .is_object()
            .then(|| prior["override"].clone());
        self.evict(key)
    }
    pub fn insert(&mut self, item: Entry<T>) -> Result<Vec<Entry<T>>, Entry<T>> {
        if self.entries.iter().any(|e| e.key == item.key && e.running) {
            return Err(item);
        }
        let mut out: Vec<_> = self.evict(&item.key).into_iter().collect();
        self.entries.push_back(item);
        let excess = self
            .entries
            .len()
            .saturating_sub(self.bounds.max_size.unwrap_or(MAX_SIZE));
        let keys: Vec<_> = self
            .entries
            .iter()
            .take(excess)
            .filter(|e| !e.running)
            .map(|e| e.key.clone())
            .collect();
        out.extend(keys.iter().filter_map(|k| self.evict(k)));
        Ok(out)
    }
    pub fn sweep(&mut self, now: f64, rss_mb: Option<u64>) -> Vec<Entry<T>> {
        let ttl = self.bounds.idle_ttl_secs.unwrap_or(IDLE_TTL_SECONDS);
        let idle: Vec<_> = self
            .entries
            .iter()
            .filter(|e| !e.running && e.activity.is_some_and(|t| now - t > ttl))
            .map(|e| e.key.clone())
            .collect();
        let mut out: Vec<_> = idle.iter().filter_map(|k| self.evict(k)).collect();
        if self
            .bounds
            .memory_high_mb
            .zip(rss_mb)
            .is_some_and(|(limit, rss)| rss >= limit as u64)
        {
            let list: Vec<_> = self.entries.iter().collect();
            let keys: Vec<_> = plan_pressure_evictions(
                &list,
                |e| !e.running && e.persistence_current,
                self.bounds.max_evictions_per_pass,
                self.bounds.protect_recent,
            )
            .into_iter()
            .map(|e| e.key.clone())
            .collect();
            out.extend(keys.iter().filter_map(|k| self.evict(k)));
        }
        out
    }
}

crate::hermes_cli::config::readers! {
    Cfg {
        memory_provider ["memory", "provider"],
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Snapshot {
        had_override,
        override_field ["override"] || {},
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Override {
        api_mode,
        base_url,
        model,
        provider,
        request_overrides,
    }
    Runtime {
        api_mode => "",
        capabilities || {},
        provider => "",
        request_overrides || {},
        requested_provider => "",
    }
}

crate::native::inputs::required! {
    Override {
        base_url,
        model,
    }
    Pin {
        channel_prompt,
        context_key,
        context_prompt,
        parent_chat_id,
        redact_pii,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Override {
        request_overrides ["request_overrides"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Persisted {
        model,
        provider,
    }
}

crate::native::inputs::assign! {
    Override {
        set_base_url ["base_url"],
        set_capabilities ["capabilities"],
        set_request_overrides ["request_overrides"],
    }
    RuntimeKwargs {
        set_request_overrides ["request_overrides"],
    }
}

crate::native::inputs::checks! {
    Override {
        has_base_url ["base_url"] truthy,
        has_model ["model"] truthy,
    }
    Snapshot {
        has_had_override ["had_override"] truthy,
    }
}
