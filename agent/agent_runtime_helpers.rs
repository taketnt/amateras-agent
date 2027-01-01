pub use super::think_scrubber::strip_think_blocks;
use serde_json::{json, Value};

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Process-local diagnostics only. SQLite revision checks still decide
/// whether a write is safe. Each guard removes only its own registration.
#[derive(Default, Clone)]
pub(crate) struct InFlightTurns(Arc<Mutex<HashMap<String, Vec<ActiveTurn>>>>);

#[derive(Clone, Copy)]
struct ActiveTurn {
    id: u64,
    started: Instant,
}

pub(crate) struct TurnRegistration {
    registry: InFlightTurns,
    session: String,
    id: u64,
    pub(crate) overlap: Option<String>,
}

impl InFlightTurns {
    fn active(&self) -> std::sync::MutexGuard<'_, HashMap<String, Vec<ActiveTurn>>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub(crate) fn note_turn_start(&self, session: &str) -> TurnRegistration {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let now = Instant::now();
        let mut active = self.active();
        let turns = active.entry(session.to_owned()).or_default();
        let overlap=turns.last().map(|previous|{
            let seconds=now.saturating_duration_since(previous.started).as_secs();
            format!("ターン {id} の開始時に、同じセッションでターン {} が処理中です（開始から{seconds}秒）。履歴の保存が競合する可能性があります。",previous.id)
        });
        turns.push(ActiveTurn { id, started: now });
        TurnRegistration {
            registry: self.clone(),
            session: session.to_owned(),
            id,
            overlap,
        }
    }
}

impl Drop for TurnRegistration {
    fn drop(&mut self) {
        let mut active = self.registry.active();
        if let Some(turns) = active.get_mut(&self.session) {
            turns.retain(|t| t.id != self.id);
            if turns.is_empty() {
                active.remove(&self.session);
            }
        }
    }
}

const HEAL_WINDOW: Duration = Duration::from_secs(EMPTY_HEAL_WINDOW_S as u64);
const HEAL_CAPACITY: usize = EMPTY_HEAL_MAX_SESSIONS;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct HealStats {
    pub heal_events: u64,
    pub messages_healed: u64,
    pub escalated: bool,
}

struct Window {
    start: Instant,
    passes: u64,
    escalated: bool,
    totals: HealStats,
}

#[derive(Default)]
struct HealState {
    windows: HashMap<String, Window>,
    recent: VecDeque<String>,
    // Counter eviction must neither repeat nor cancel a user notice.
    notified: HashSet<String>,
    pending: HashMap<String, u64>,
}

#[derive(Clone, Default)]
pub struct HealMonitor(Arc<Mutex<HealState>>);

#[derive(Debug, PartialEq, Eq)]
pub enum HealLevel {
    Warning,
    Error,
}

pub fn heal_escalation_threshold(config: &Value) -> i64 {
    let v = &config["agent"]["sanitizer_heal_escalation_threshold"];
    v.as_i64()
        .or_else(|| v.as_str()?.trim().parse().ok())
        .or_else(|| v.as_bool().map(i64::from))
        .or_else(|| v.as_f64().map(|n| n as i64))
        .unwrap_or(EMPTY_HEAL_ESCALATE_AFTER)
}

fn session_key(id: &str) -> &str {
    if id.is_empty() {
        "-"
    } else {
        id
    }
}

impl HealMonitor {
    fn state(&self) -> std::sync::MutexGuard<'_, HealState> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn record(&self, session: &str, healed: usize, threshold: i64) -> Option<HealLevel> {
        self.record_at(session, healed, threshold, Instant::now())
    }
    fn record_at(
        &self,
        session: &str,
        healed: usize,
        threshold: i64,
        now: Instant,
    ) -> Option<HealLevel> {
        if healed == 0 {
            return None;
        }
        let key = session_key(session);
        let mut state = self.state();
        state.recent.retain(|id| id != key);
        state.recent.push_back(key.to_string());
        if state.recent.len() > HEAL_CAPACITY {
            if let Some(old) = state.recent.pop_front() {
                state.windows.remove(&old);
            }
        }
        let window = state.windows.entry(key.into()).or_insert_with(|| Window {
            start: now,
            passes: 0,
            escalated: false,
            totals: HealStats::default(),
        });
        if now.saturating_duration_since(window.start) > HEAL_WINDOW {
            window.start = now;
            window.passes = 0;
            window.escalated = false;
        }
        window.passes = window.passes.saturating_add(1);
        window.totals.heal_events = window.totals.heal_events.saturating_add(1);
        window.totals.messages_healed = window.totals.messages_healed.saturating_add(healed as u64);
        if window.escalated {
            return None;
        }
        if threshold <= 0 || window.passes < threshold as u64 {
            return Some(HealLevel::Warning);
        }
        window.escalated = true;
        let total = window.totals.heal_events;
        if state.notified.insert(key.into()) {
            state.pending.insert(key.into(), total);
        }
        Some(HealLevel::Error)
    }
    pub fn get_sanitizer_heal_stats(&self, session: &str) -> Option<HealStats> {
        let key = session_key(session);
        let state = self.state();
        let window = state.windows.get(key)?;
        Some(HealStats {
            escalated: state.notified.contains(key),
            ..window.totals
        })
    }
    pub fn consume_pending_sanitizer_heal_notice(&self, session: &str) -> Option<String> {
        let passes = self.state().pending.remove(session_key(session))?;
        Some(format!("会話履歴に空の発言があり、送信時に{passes}回補いました。会話は続けられます。繰り返す場合は新しいセッションを開始してください。"))
    }
}

/// A provider may own a private monitor or share one across session handles.
/// The session key is diagnostic state only and is never added to model input.
#[derive(Clone, Default)]
pub struct RepairScope {
    monitor: HealMonitor,
    session: String,
}
impl RepairScope {
    pub fn new(monitor: HealMonitor, session: impl Into<String>) -> Self {
        Self {
            monitor,
            session: session.into(),
        }
    }
    pub fn stats(&self) -> Option<HealStats> {
        self.monitor.get_sanitizer_heal_stats(&self.session)
    }
    pub(crate) fn observe(&self, count: usize, config: &Value) -> Option<String> {
        self.monitor
            .record(&self.session, count, heal_escalation_threshold(config));
        self.monitor
            .consume_pending_sanitizer_heal_notice(&self.session)
    }
}
pub fn merge_user_content(previous: &Value, current: &Value) -> Option<Value> {
    if let (Some(a), Some(b)) = (previous.as_str(), current.as_str()) {
        return Some(
            format!(
                "{a}{}{b}",
                if a.is_empty() || b.is_empty() {
                    ""
                } else {
                    "\n\n"
                }
            )
            .into(),
        );
    }
    let mut parts = Vec::new();
    for side in [previous, current] {
        match side {
            Value::Array(a) => parts.extend_from_slice(a),
            Value::String(s) => {
                if !s.is_empty() {
                    parts.push(json!({"type":"text","text":s}))
                }
            }
            _ => return None,
        }
    }
    Some(Value::Array(parts))
}
pub fn drop_thinking_only_and_merge_users(
    messages: &[Value],
    nudge: Option<&str>,
    thinking_only: impl Fn(&Value) -> bool,
    merge_metadata: impl Fn(&mut Value, &Value),
) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    for row in messages {
        let fields = checks::Msg(row);
        let user = fields.role_is_user();
        if (user && nudge.is_some_and(|s| row["content"] == s))
            || (fields.role_is_assistant() && thinking_only(row))
        {
            continue;
        }
        if let Some(last) = out.last_mut().filter(|m| user && m["role"] == "user") {
            if let Some(body) = merge_user_content(&last["content"], &row["content"]) {
                merge_metadata(last, row);
                last["content"] = body;
                continue;
            }
        }
        out.push(row.clone())
    }
    out
}
pub fn cache_ttl_means_disabled(ttl: &Value) -> bool {
    ttl.is_null()
        || ttl == false
        || ttl.as_str().is_some_and(|s| {
            matches!(
                s.to_ascii_lowercase().as_str(),
                "off" | "false" | "disabled" | "no" | "none"
            )
        })
}
pub fn prompt_caching_disabled_from_config(cfg: &Value) -> bool {
    cfg["prompt_caching"]
        .get("cache_ttl")
        .is_some_and(cache_ttl_means_disabled)
}

use crate::session_rules::turns::{
    coalesce_tool_call_id, tool_call_id_variants, tool_result_id_variants,
};

const CORRUPTION: &str = "[Tool call arguments were corrupted in this session and have been dropped to keep the conversation alive.]";

fn mark_result(row: &mut Value) {
    let content = &mut row["content"];
    match content {
        Value::String(s) if s.starts_with(CORRUPTION) => return,
        Value::String(s) if !s.is_empty() => s.insert_str(0, &format!("{CORRUPTION}\n")),
        Value::String(_) | Value::Null => *content = json!(CORRUPTION),
        // Keep image parts structured so the destination's image policy still applies.
        Value::Array(parts) => {
            if parts.first().is_some_and(|p| p["text"] == CORRUPTION) {
                return;
            }
            parts.insert(0, json!({"type":"text","text":CORRUPTION}));
        }
        v if v["_multimodal"] == true && v["content"].is_array() => {
            let summary = super::tool_dispatch_helpers::trajectory_content(v);
            *v = json!(format!(
                "{CORRUPTION}\n{}",
                summary.as_str().unwrap_or_default()
            ));
        }
        v => *v = json!(format!("{CORRUPTION}\n{v}")),
    }
    invalidate_replay(row);
}

fn invalidate_replay(row: &mut Value) {
    if let Some(map) = row.as_object_mut() {
        for key in [
            "_db_persisted",
            "_db_row_snapshot",
            "api_content",
            "codex_message_items",
            "anthropic_content_blocks",
            "bedrock_content_blocks",
        ] {
            map.remove(key);
        }
    }
}

/// Repairs historical calls only. Empty arguments are normalized without
/// counting them as corruption. Never execute a repaired call or log its body.
pub fn sanitize_tool_call_arguments(rows: &mut Vec<Value>) -> usize {
    let mut repaired = 0;
    let mut i = 0;
    while i < rows.len() {
        let (prev, tail) = rows.split_at_mut(i + 1);
        let row = &mut prev[i];
        i += 1;
        if row["role"] != "assistant" {
            continue;
        }
        let Some(calls) = row.get_mut("tool_calls").and_then(Value::as_array_mut) else {
            continue;
        };
        let mut changed = false;
        let mut missing = Vec::new();
        for call in calls {
            if !call["function"].is_object() {
                continue;
            }
            let args = result_inputs::Function(&call["function"]).arguments();
            let corrupt = match args {
                Value::Null => false,
                Value::String(s) if s.trim().is_empty() => false,
                Value::String(s) if serde_json::from_str::<Value>(s).is_err() => true,
                _ => continue,
            };
            call["function"]["arguments"] = json!("{}");
            changed = true;
            if !corrupt {
                continue;
            }
            repaired += 1;
            let ids = tool_call_id_variants(call);
            if let Some(result) = tail
                .iter_mut()
                .take_while(|r| r["role"] == "tool")
                .find(|r| !ids.is_disjoint(&tool_result_id_variants(&r["tool_call_id"])))
            {
                mark_result(result);
            } else {
                let id = coalesce_tool_call_id(call);
                let name = call["function"]["name"].as_str().unwrap_or_default();
                if !id.is_empty() && missing.iter().any(|r: &Value| r["tool_call_id"] == id) {
                    continue;
                }
                missing.push(json!({"role":"tool","name":name,"tool_name":name,"tool_call_id":(!id.is_empty()).then_some(id),"content":CORRUPTION}));
            }
        }
        if changed {
            invalidate_replay(row);
        }
        if !missing.is_empty() {
            rows.splice(i..i, missing);
        }
    }
    repaired
}

use super::{
    tool_dispatch_helpers::trajectory_content,
    trajectory::{convert_scratchpad_to_think, redact_trajectory_value, text, Redactor},
};

fn encoded_block(mut item: Value, redact: &Redactor<'_>) -> Result<String, String> {
    redact_trajectory_value(&mut item, redact)?;
    // A literal closing tag in a JSON string must not terminate the block.
    Ok(item.to_string().replace('<', "\\u003c"))
}

fn trajectory_assistant(
    row: &Value,
    calls: &[Value],
    redact: &Redactor<'_>,
) -> Result<String, String> {
    let mut body = String::new();
    let msg = wire_inputs::Msg(row);
    if let Some(reason) = msg.reasoning().as_str().filter(|s| !s.trim().is_empty()) {
        body.push_str(&format!("<think>\n{}\n</think>\n", text(reason, redact)?));
    }
    let content = trajectory_content(msg.content());
    let raw = match &content {
        Value::Array(parts) => parts
            .iter()
            .filter_map(|p| {
                p.as_str()
                    .or_else(|| result_inputs::Part(p).text().as_str())
            })
            .collect::<String>(),
        v => v.as_str().unwrap_or_default().to_owned(),
    };
    if calls.is_empty() || !raw.trim().is_empty() {
        body.push_str(&convert_scratchpad_to_think(&text(&raw, redact)?));
        if !calls.is_empty() {
            body.push('\n');
        }
    }
    if !body.contains("<think>") {
        body.insert_str(0, "<think>\n</think>\n");
    }
    for call in calls {
        let f = &call["function"];
        let Some(name) = f["name"].as_str() else {
            continue;
        };
        let args = match &f["arguments"] {
            Value::String(s) => serde_json::from_str::<Value>(s).unwrap_or_else(|_| json!({})),
            Value::Null => json!({}),
            v => v.clone(),
        };
        let block = encoded_block(json!({"name":name,"arguments":args}), redact)?;
        body.push_str(&format!("<tool_call>\n{block}\n</tool_call>\n"));
    }
    Ok(body.trim().to_owned())
}

fn trajectory_response(
    row: &Value,
    call: Option<&Value>,
    redact: &Redactor<'_>,
) -> Result<String, String> {
    let name = call
        .and_then(|c| wire_inputs::ToolCall(c).function()["name"].as_str())
        .unwrap_or("unknown");
    let mut content = trajectory_content(wire_inputs::Msg(row).content());
    if let Some(raw) = content
        .as_str()
        .filter(|s| s.trim_start().starts_with(['{', '[']))
    {
        if let Ok(parsed) = serde_json::from_str::<Value>(raw) {
            content = trajectory_content(&parsed);
        }
    }
    let block = encoded_block(
        json!({"tool_call_id":row["tool_call_id"].as_str().unwrap_or_default(),"name":name,"content":content}),
        redact,
    )?;
    Ok(format!("<tool_response>\n{block}\n</tool_response>"))
}

/// The first history row is the original query, supplied separately here.
/// Contiguous tool responses form a single training turn.
pub fn convert_to_trajectory_format(
    history: &[Value],
    query: &str,
    tools: &[Value],
    redact: &Redactor<'_>,
) -> Result<Vec<Value>, String> {
    let definitions = tools
        .iter()
        .map(|tool| encoded_block(tool.clone(), redact))
        .collect::<Result<Vec<_>, _>>()?
        .join("\n");
    let prompt=format!("You may call one or more functions to assist the user. If none are relevant, answer directly. Do not guess missing arguments. Available functions:\n<tools>\n{definitions}\n</tools>\nFor each call, put a JSON object with a string name and an arguments object inside <tool_call> </tool_call>. Results appear inside <tool_response> </tool_response>.");
    let mut turns = vec![
        json!({"from":"system","value":prompt}),
        json!({"from":"human","value":text(query,redact)?}),
    ];
    let mut i = 1;
    while let Some(row) = history.get(i) {
        i += 1;
        match row["role"].as_str() {
            Some("user") => {
                let mut value = trajectory_content(&row["content"]);
                redact_trajectory_value(&mut value, redact)?;
                turns.push(json!({"from":"human","value":value}));
            }
            Some("assistant") => {
                let calls = row["tool_calls"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or_default();
                let body = trajectory_assistant(row, calls, redact)?;
                turns.push(json!({"from":"gpt","value":body}));
                if calls.is_empty() {
                    continue;
                }
                let mut responses = Vec::new();
                while let Some(result) = history.get(i).filter(|m| m["role"] == "tool") {
                    responses.push(trajectory_response(
                        result,
                        calls.get(responses.len()),
                        redact,
                    )?);
                    i += 1;
                }
                if !responses.is_empty() {
                    turns.push(json!({"from":"tool","value":responses.join("\n")}));
                }
            }
            _ => {}
        }
    }
    Ok(turns)
}

pub(crate) fn has_payload(row: &Value) -> bool {
    fn present(v: &Value) -> bool {
        match v {
            Value::Null => false,
            Value::String(s) => !s.is_empty(),
            Value::Array(a) => !a.is_empty(),
            Value::Object(o) => !o.is_empty(),
            Value::Bool(b) => *b,
            Value::Number(n) => n.as_f64() != Some(0.),
        }
    }
    let nonblank = |v: &Value| v.as_str().is_some_and(|s| !s.trim().is_empty());
    let content = match &row["content"] {
        Value::String(s) => !s.trim().is_empty(),
        Value::Array(parts) => parts.iter().any(|p| {
            if p.is_object() {
                result_inputs::Part(p).type_field() != "text"
                    || nonblank(result_inputs::Part(p).text())
            } else {
                present(p)
            }
        }),
        other => !other.is_null(),
    };
    content
        || nonblank(&row["reasoning_content"])
        || [
            "tool_calls",
            "reasoning",
            "reasoning_details",
            "codex_message_items",
            "codex_reasoning_items",
        ]
        .iter()
        .any(|k| present(&row[*k]))
}

pub fn fill_empty_non_final_wire_payload(row: &mut Value, is_final: bool) -> bool {
    if is_final || !matches!(row["role"].as_str(), Some("user" | "assistant")) || has_payload(row) {
        return false;
    }
    row["content"] = json!(super::agent_runtime_helpers_placeholders::INTERRUPTED_PLACEHOLDER);
    true
}

pub fn repair_empty_non_final_messages(rows: &mut [Value]) -> usize {
    let Some((_, prior)) = rows.split_last_mut() else {
        return 0;
    };
    prior
        .iter_mut()
        .map(|row| usize::from(fill_empty_non_final_wire_payload(row, false)))
        .sum()
}

fn normalize_call_list(row: &mut Value) {
    if row["role"] != "assistant" {
        return;
    }
    let Some(map) = row.as_object_mut() else {
        return;
    };
    if let Some(Value::Array(calls)) = map.get_mut("tool_calls") {
        calls.retain(|c| !coalesce_tool_call_id(c).is_empty());
        for call in calls.iter_mut() {
            let f = &mut call["function"];
            if !f.is_object() {
                *f = json!({"arguments":"{}"});
            }
            if f["name"].as_str().is_none_or(str::is_empty) {
                f["name"] = json!("invalid_tool_call");
            }
        }
        if !calls.is_empty() {
            return;
        }
    }
    map.remove("tool_calls");
}

// Match before coercion: "a.b" and "a_b" can be distinct tools. Rewriting
// one first would either discard its receipt or attach it to the other call.
fn repair_invalid_tool_call_names(row: &mut Value, results: &mut [Value]) {
    let mut rewritten = std::collections::HashMap::new();
    for call in row
        .get_mut("tool_calls")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        let raw = call["function"]["name"].as_str().unwrap_or_default();
        let safe = super::message_sanitization::coerce_tool_name(raw, "invalid_tool_call");
        if raw != safe {
            let id = call["id"].as_str().unwrap_or_default().to_owned();
            rewritten.insert(id, (raw.to_owned(), safe.clone()));
            call["function"]["name"] = safe.into();
        }
    }
    if rewritten.is_empty() {
        return;
    }
    for result in results {
        let id = result["tool_call_id"].as_str().unwrap_or_default();
        if let Some((raw, safe)) = rewritten.get(id) {
            for k in ["name", "tool_name"] {
                if result[k].as_str() == Some(raw.as_str()) {
                    result[k] = json!(safe);
                }
            }
        }
    }
}

/// Scope matching to the adjacent tool run. A new assistant turn can
/// legitimately reuse a provider ID consumed by a previous turn.
pub fn sanitize_api_messages(rows: Vec<Value>) -> Vec<Value> {
    sanitize_with_repair_count(rows).0
}

pub(super) fn sanitize_with_repair_count(mut rows: Vec<Value>) -> (Vec<Value>, usize) {
    use crate::session_rules::{
        recovery::alias_duplicate_occurrence_wire_ids,
        turns::{TOOL_CALL_UID, TOOL_CALL_UIDS},
    };
    rows.retain(|r| {
        matches!(
            r["role"].as_str(),
            Some("user" | "assistant" | "tool" | "system" | "developer" | "function")
        )
    });
    super::request_tool_rows::drop_results_without_ids(&mut rows);
    rows.iter_mut().for_each(normalize_call_list);
    let mut out = Vec::with_capacity(rows.len());
    let mut input = rows.into_iter().peekable();
    while let Some(mut row) = input.next() {
        if row["role"] == "tool" {
            continue;
        }
        if row["role"] != "assistant" || !row["tool_calls"].is_array() {
            out.push(row);
            continue;
        }
        let mut run = vec![];
        while let Some(result) = input.next_if(|m| m["role"] == "tool") {
            run.push(result);
        }
        let mut results = alias_duplicate_occurrence_wire_ids(&mut row, run);
        repair_invalid_tool_call_names(&mut row, &mut results);
        out.push(row);
        out.extend(results);
    }
    for row in &mut out {
        if let Some(map) = row.as_object_mut() {
            for field in [TOOL_CALL_UID, TOOL_CALL_UIDS, "_projected_orphan"] {
                map.remove(field);
            }
        }
    }
    let count = repair_empty_non_final_messages(&mut out);
    (out, count)
}

use super::prompt_cache_boundary::StablePrefixes;
use super::prompt_cache_scope::hostname;
use super::prompt_caching::{self, PromptCachePlan, Route};

pub fn configured_cache_ttl(config: &Value) -> Option<&str> {
    config["prompt_caching"]["cache_ttl"]
        .as_str()
        .filter(|s| matches!(*s, "5m" | "1h"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacheLayout {
    Disabled,
    Envelope,
    Native,
}

fn cache_model(options: &Value) -> &str {
    let model = &options["model"];
    model
        .as_str()
        .or_else(|| model["model"].as_str())
        .or_else(|| model["default"].as_str())
        .unwrap_or_default()
        .trim()
}

fn openrouter_cache_family(model: &str) -> bool {
    let slug = model.rsplit('/').next().unwrap_or_default();
    model.contains("claude")
        || model.contains("moonshot")
        || slug == "k3"
        || [
            "kimi-", "kimi_", "k1.", "k1-", "k2.", "k2-", "k25", "k3.", "k3-",
        ]
        .iter()
        .any(|s| slug.starts_with(s))
}

/// Only the resolved endpoint and local declarations may grant markers.
/// Never infer support from a URL path, a credential, or a remote probe.
fn layout(options: &Value, route: &Route<'_>) -> CacheLayout {
    use CacheLayout::*;
    if options["cache_disabled"] == true || prompt_caching_disabled_from_config(route.config) {
        return Disabled;
    }
    let mode = options["api_mode"].as_str().unwrap_or("chat_completions");
    let native = match mode {
        "anthropic_messages" => true,
        "chat_completions" => false,
        _ => return Disabled,
    };
    let provider = route.provider.trim().to_ascii_lowercase();
    let url = options["base_url"].as_str().unwrap_or_default();
    let host = hostname(url);
    let model = cache_model(options);
    let lower = model.to_ascii_lowercase();
    let relay = !prompt_caching::envelope_tool_part_cache_markers_supported(&provider, url);
    if !url.is_empty() {
        if let Some(allow) =
            crate::hermes_cli::config_providers::get_custom_provider_model_capability(
                model,
                url,
                "prompt_caching",
                route.config,
            )
        {
            return match (allow, native) {
                (false, _) => Disabled,
                (true, true) => Native,
                (true, false) => Envelope,
            };
        }
    }
    if native {
        return if provider == "anthropic" || host == "api.anthropic.com" || lower.contains("claude")
        {
            Native
        } else {
            Disabled
        };
    }
    if let Some(allow) = route.learned_or_catalog_markers(
        options["learned_cache_markers"].as_bool(),
        model,
        &options["cache_capabilities"],
    ) {
        return if allow { Envelope } else { Disabled };
    }
    if (host == "openrouter.ai" || host.ends_with(".openrouter.ai"))
        && openrouter_cache_family(&lower)
        || relay && lower.contains("claude")
    {
        return Envelope;
    }
    Disabled
}

fn cache_profiles(options: &Value) -> Value {
    let mut profiles = json!({});
    for (key, profile) in [
        ("inferred_provider", &options["inferred_profile"]),
        ("provider", &options["profile"]),
    ] {
        if !profile.is_object() {
            continue;
        }
        let Some(name) = options[key].as_str().filter(|s| !s.trim().is_empty()) else {
            continue;
        };
        profiles[name.trim().to_ascii_lowercase()] = json!({
            "name":profile["name"],
            "prompt_cache_max_ttl":profile["prompt_cache_max_ttl"],
            "prompt_cache_markers_from_catalog":profile["prompt_cache_markers_from_catalog"]
        });
    }
    profiles
}

fn cache_route<'a>(options: &'a Value, profiles: &'a Value) -> Route<'a> {
    Route {
        provider: options["provider"].as_str().unwrap_or_default(),
        inferred_provider: options["inferred_provider"].as_str().unwrap_or_default(),
        profiles,
        config: &options["config"],
    }
}

pub fn anthropic_prompt_cache_policy(options: &Value) -> CacheLayout {
    layout(options, &cache_route(options, &cache_profiles(options)))
}

fn requested_ttl(options: &Value) -> (&str, bool) {
    let config = &options["config"];
    if let Some(ttl) = configured_cache_ttl(config) {
        return (ttl, false);
    }
    if config["prompt_caching"]
        .get("cache_ttl")
        .is_some_and(|v| v != "auto")
    {
        return ("5m", false);
    }
    let resolved = prompt_caching::auto_cache_ttl_for_agent(
        options["platform"].as_str(),
        &options["env"],
        options["finite_turn"].as_bool(),
        &options["policy"],
    );
    let mut tier = super::prompt_cache_lifecycle::tier::AdaptiveTier::new(resolved, true);
    let snapshot = &options["cache_touch"];
    let touch = super::prompt_cache_lifecycle::tier::Touch {
        refreshed_at: snapshot["refreshed_at"].as_f64(),
        in_flight: snapshot["in_flight"].as_f64(),
        certainly_warm: snapshot["certainly_warm"] == true,
        edge_compacted: snapshot["edge_compacted"] == true,
        reason: snapshot["reason"].as_str().unwrap_or_default().into(),
        requested_ttl: snapshot["requested_ttl"]
            .as_str()
            .unwrap_or_default()
            .into(),
    };
    let upgraded = tier.maybe_upgrade_cache_tier(
        options["session_id"].as_str().unwrap_or_default(),
        &mut Default::default(),
        &touch,
        resolved == "1h",
        snapshot["now"].as_f64().unwrap_or(f64::NAN),
    );
    (if upgraded { "1h" } else { "5m" }, true)
}

/// Plan from the final, tool-projected history. No markers are written back
/// to the saved conversation, tool registry, or the profile snapshot.
pub fn plan_cache_sections_for_destination(
    mut messages: Vec<Value>,
    tools: Vec<Value>,
    options: &Value,
) -> PromptCachePlan {
    let profiles = cache_profiles(options);
    let route = cache_route(options, &profiles);
    let policy = layout(options, &route);
    let prefixes = StablePrefixes::default();
    if policy == CacheLayout::Disabled {
        if prompt_caching::count_cache_markers(&messages, &tools) == 0 {
            return PromptCachePlan { messages, tools };
        }
        prompt_caching::strip_anthropic_cache_control(&mut messages, &prefixes);
        return PromptCachePlan {
            messages,
            tools: prompt_caching::strip_anthropic_tool_cache_control(&tools),
        };
    }
    for prefix in options["stable_user_prefixes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        prefixes.register_stable_prefix(prefix);
    }
    let url = options["base_url"].as_str().unwrap_or_default();
    let (tier, auto) = requested_ttl(options);
    let native = policy == CacheLayout::Native;
    let plan = prompt_caching::Options {
        cache_ttl: route.effective_cache_ttl(tier, cache_model(options), auto),
        native_anthropic: native,
        static_system_prefix: options["static_system_prefix"].as_str(),
        session_system_prompt: options["session_system_prompt"].as_str(),
        direct_native_tool_cache: native && hostname(url) == "api.anthropic.com",
        tool_part_markers: prompt_caching::envelope_tool_part_cache_markers_supported(
            route.provider,
            url,
        ),
    };
    prompt_caching::plan_owned(messages, tools, &plan, &prefixes)
}

/// Match only a spelling of an available name. A similarity score is never
/// authority to dispatch a different operation.
pub(crate) fn repair_tool_call<'a>(raw: &str, available: &'a [&str]) -> Option<&'a str> {
    let name = raw.split(['"', '\'', '<', '>']).next()?;
    if name.is_empty() || name.len() > 128 || !name.is_ascii() {
        return None;
    }
    let mut camel = String::new();
    for (i, ch) in name.chars().enumerate() {
        if i > 0 && ch.is_ascii_uppercase() {
            camel.push('_');
        }
        camel.push(ch.to_ascii_lowercase());
    }
    let lower = name.to_ascii_lowercase();
    let normalized = lower.replace([' ', '-'], "_");
    let mut forms = [lower.as_str(), normalized.as_str(), camel.as_str()];
    for _ in 0..=2 {
        for form in &mut forms {
            if let Some(&valid) = available.iter().find(|&&v| v == *form && !v.is_empty()) {
                return Some(valid);
            }
            *form = form
                .strip_suffix("tool")
                .unwrap_or("")
                .trim_end_matches(['_', '-']);
        }
    }
    None
}
/// Only deliver after a real tool round, never on a synthetic retry prompt.
pub(crate) fn pending_steer_for_request(agent: &crate::Agent, request: &[Value]) -> Option<Value> {
    use super::turn_iteration_prep::has_live_tool_tail;
    if !has_live_tool_tail(agent.history()) || !has_live_tool_tail(request) {
        return None;
    }
    agent.interrupts.take_steer_for_dispatch()
}

pub const ORDERED_TOOL_CALL_TAG_NAMES: &[&str] = &[
    "tool_call",
    "tool_calls",
    "tool_result",
    "function_call",
    "function_calls",
    "toolcall",
];

pub fn matches_transient_transport_errors(value: &str) -> bool {
    matches!(
        value,
        "ReadTimeout"
            | "ConnectTimeout"
            | "PoolTimeout"
            | "ConnectError"
            | "ReadError"
            | "RemoteProtocolError"
            | "APIConnectionError"
            | "APITimeoutError"
    )
}

crate::native::inputs::fields! {
    Body {
        error,
    }
    ClientKwargs {
        timeout,
    }
    Msg {
        content,
        name,
        reasoning,
        role,
    }
    Payload {
        code,
        error,
        error_description,
        message,
        type_field ["type"],
    }
    ToolCall {
        function,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Content {
        content || "",
        text,
    }
    Entry {
        base_url,
        name || "",
        provider || "",
    }
    Function {
        arguments,
    }
    Part {
        text,
        type_field ["type"] || "",
    }
    Snapshot {
        client,
    }
    State {
        total_events => 0,
        total_healed => 0,
    }
}

pub const EMPTY_HEAL_ESCALATE_AFTER: i64 = 3;
pub const EMPTY_HEAL_WINDOW_S: f64 = 600.0;
pub const EMPTY_HEAL_MAX_SESSIONS: usize = 1024;
pub const DEGENERATE_FINAL_MAX_CHARS: usize = 24;
pub const TRAILING_CONTINUE_INTENT_MAX_CHARS: usize = 400;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Context {
        message || "",
    }
    Detail {
        content,
        summary,
        text,
        thinking,
    }
    EffModel {
        default_field ["default"] || "",
        model,
    }
}

/// Local conversion of an existing provider response. Never feed the
/// extracted fields into the displayed answer or diagnostic log.
pub fn extract_reasoning(message: &Value) -> Option<String> {
    use crate::session_rules::turns::flatten_message_text;
    let mut parts = Vec::new();
    let mut seen = HashSet::new();
    for key in ["reasoning", "reasoning_content"] {
        let part = flatten_message_text(&message[key], "");
        if !part.is_empty() && seen.insert(part.clone()) {
            parts.push(part)
        }
    }
    for detail in message["reasoning_details"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|v| v.is_object())
    {
        let d = runtime_inputs::Detail(detail);
        if let Some(value) = [d.summary(), d.thinking(), d.content(), d.text()]
            .into_iter()
            .find(|v| crate::native::json_truthy(v))
        {
            let part = flatten_message_text(value, "");
            if !part.is_empty() && seen.insert(part.clone()) {
                parts.push(part)
            }
        }
    }
    if parts.is_empty() {
        let content = &message["content"];
        if content.is_array() {
            let text = super::reasoning_carriers::typed_block_reasoning(content, true);
            return (!text.is_empty()).then_some(text);
        }
        let raw = content.as_str()?;
        let lower = raw.to_ascii_lowercase();
        for (open, close) in super::think_scrubber::THINK_OPEN_TAGS
            .iter()
            .zip(super::think_scrubber::THINK_CLOSE_TAGS)
        {
            let mut from = 0;
            while let Some(offset) = lower[from..].find(open) {
                let start = from + offset + open.len();
                let Some(width) = lower[start..].find(close) else {
                    break;
                };
                let part = raw[start..start + width].trim();
                if !part.is_empty() && seen.insert(part.to_owned()) {
                    parts.push(part.to_owned())
                }
                from = start + width + close.len();
            }
        }
    }
    (!parts.is_empty()).then(|| parts.join("\n\n"))
}

crate::native::inputs::required! {
    ClientKwargs {
        base_url,
    }
    Cursor {
        prefix,
    }
    Function {
        arguments,
    }
    HookIds {
        conversation_id,
    }
    Msg {
        content,
        reasoning,
        role,
        tool_calls,
    }
    Rt {
        anthropic_base_url,
        api_mode,
        base_url,
        client_kwargs,
        model,
        provider,
        runtime_capabilities,
    }
    State {
        count,
        escalated,
        total_events,
        total_healed,
        window_start,
    }
    ToolCall {
        function,
    }
    ToolMsg {
        content,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    ClientKwargs {
        http_client ["http_client"],
    }
    Context {
        message ["message"],
        reset_at ["reset_at"],
    }
    ModelLower {
        claude ["claude"],
        moonshot ["moonshot"],
        qwen ["qwen"],
    }
    Msg {
        tool_calls ["tool_calls"],
    }
    Payload {
        reset_at ["reset_at"],
        resets_at ["resets_at"],
    }
    Rt {
        runtime_capabilities ["runtime_capabilities"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Content {
        text_or_content ["text", "content"],
    }
    Detail {
        summary_or_thinking_or_content_or_text ["summary", "thinking", "content", "text"],
    }
    EffModel {
        model_or_default ["model", "default"],
    }
    Payload {
        code_or_type_or_error ["code", "type", "error"],
        message_or_error_description ["message", "error_description"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Agg {
        model || "",
        provider || "",
    }
    Candidate {
        role,
        tool_call_id,
    }
    Cursor {
        prefix,
    }
    Entry {
        provider_key || "",
    }
    Exts {
        network_stream,
    }
    Fn {
        name,
    }
    Prev {
        content => "",
        role,
    }
    Rt {
        api_mode || "",
        base_url || "",
        capabilities,
        model || "",
        reasoning_echo_flag => false,
        request_overrides || {},
    }
    Tc {
        function,
    }
    ToolMsg {
        content,
        tool_call_id => "",
    }
}

crate::native::inputs::edits! {
    ClientKwargs {
        pop_ssl_ca_cert remove ["ssl_ca_cert"] => null,
        pop_ssl_verify remove ["ssl_verify"] => null,
        setdefault_max_retries insert ["max_retries"] => 0,
    }
    Overrides {
        pop_extra_body remove ["extra_body"] => null,
    }
}

crate::native::inputs::assign! {
    ClientKwargs {
        set_base_url ["base_url"],
        set_http_client ["http_client"],
    }
    Context {
        set_message ["message"],
        set_reason ["reason"],
        set_reset_at ["reset_at"],
    }
    Cursor {
        set_prefix ["prefix"],
    }
    DispatchKwargs {
        set_skip_tool_execution_middleware ["skip_tool_execution_middleware"] => true,
    }
    DumpPayload {
        set_error ["error"],
    }
    Function {
        set_arguments ["arguments"],
    }
    Info {
        set_response_status ["response_status"],
        set_response_text ["response_text"],
    }
    Kwargs {
        set_failure_reason ["failure_reason"],
        set_model ["model"],
    }
    Msg {
        set_content ["content"],
    }
    Overrides {
        set_extra_body ["extra_body"],
    }
    Snapshot {
        set_client_kwargs ["_client_kwargs"],
    }
    State {
        set_escalated ["escalated"] => true,
        set_total_events ["total_events"],
        set_total_healed ["total_healed"],
    }
    ToolMsg {
        set_content ["content"],
    }
}

crate::native::inputs::checks! {
    Candidate {
        role_is_not_tool ["role"] ne => "tool",
    }
    ClientKwargs {
        has_base_url ["base_url"] truthy,
    }
    Msg {
        has_content ["content"] truthy,
        has_reasoning ["reasoning"] truthy,
        has_tool_calls ["tool_calls"] truthy,
        role_is_assistant ["role"] eq => "assistant",
        role_is_not_assistant ["role"] ne => "assistant",
        role_is_tool ["role"] eq => "tool",
        role_is_user ["role"] eq => "user",
    }
    Prev {
        role_is_user ["role"] eq => "user",
    }
}

crate::native::inputs::normalized! {
    Agg {
        model_strip ["model"] trim true true => "",
        provider_strip ["provider"] trim true true => "",
    }
    Entry {
        provider_strip_lower ["provider"] trim_lower false true => "",
    }
    Msg {
        tool_call_id_strip ["tool_call_id"] trim false true => "",
    }
    Part {
        type_field_strip_lower ["type"] trim_lower true true => "",
    }
    Rt {
        model_strip ["model"] trim true true => "",
    }
}

#[cfg(test)]
mod repair_tests {
    use super::*;
    fn call(id: &str, args: Value) -> Value {
        json!({"id":id,"function":{"name":"find","arguments":args}})
    }
    fn batch(calls: Vec<Value>) -> Value {
        json!({"role":"assistant","tool_calls":calls,"_db_persisted":true,"api_content":"old"})
    }
    fn result(id: &str, content: Value) -> Value {
        json!({"role":"tool","tool_call_id":id,"_db_persisted":true,"content":content})
    }
    #[test]
    fn empty_arguments_do_not_create_results() {
        let mut rows = vec![batch(vec![
            call("a", Value::Null),
            call("b", json!(" \n")),
            json!({"function":{"name":"f"}}),
        ])];
        assert_eq!(sanitize_tool_call_arguments(&mut rows), 0);
        assert_eq!(rows.len(), 1);
        for item in rows[0]["tool_calls"].as_array().unwrap() {
            assert_eq!(item["function"]["arguments"], "{}");
        }
        assert!(rows[0].get("_db_persisted").is_none());
    }
    #[test]
    fn valid_json_and_non_assistant_rows_untouched() {
        let mut rows = vec![
            batch(vec![
                call("a", json!("[true]")),
                call("b", json!({"a":1})),
                call("c", json!("null")),
                Value::Null,
            ]),
            json!({"role":"user","tool_calls":[call("a",json!("{"))]}),
        ];
        let before = rows.clone();
        assert_eq!(sanitize_tool_call_arguments(&mut rows), 0);
        assert_eq!(rows, before);
    }
    #[test]
    fn existing_composite_result_marked_once() {
        let mut rows = vec![
            batch(vec![call("a|item", json!("{"))]),
            result("item", json!("ok")),
        ];
        assert_eq!(sanitize_tool_call_arguments(&mut rows), 1);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1]["content"], format!("{CORRUPTION}\nok"));
        assert!(rows[1].get("_db_persisted").is_none());
        assert!(rows[0].get("api_content").is_none());
        let saved = rows.clone();
        assert_eq!(sanitize_tool_call_arguments(&mut rows), 0);
        assert_eq!(saved, rows);
        rows[0]["tool_calls"][0]["function"]["arguments"] = json!("bad");
        assert_eq!(sanitize_tool_call_arguments(&mut rows), 1);
        assert_eq!(saved, rows);
    }
    #[test]
    fn missing_results_before_existing_in_call_order() {
        let mut first = call("item", json!("{"));
        first["call_id"] = json!("a|item");
        let mut rows = vec![
            batch(vec![first, call("b", json!("bad")), call("c", json!("{}"))]),
            result("c", json!("ok")),
        ];
        assert_eq!(sanitize_tool_call_arguments(&mut rows), 2);
        for (row, id) in rows[1..].iter().zip(["a", "b", "c"]) {
            assert_eq!(row["tool_call_id"], id);
        }
        assert_eq!(rows[1]["tool_name"], "find");
        assert_eq!(rows[3]["content"], "ok");
    }
    #[test]
    fn unrelated_turn_is_a_boundary() {
        let mut rows = vec![
            batch(vec![call("a", json!("bad"))]),
            json!({"role":"user"}),
            result("a", json!("other")),
        ];
        sanitize_tool_call_arguments(&mut rows);
        assert_eq!(rows[1]["content"], CORRUPTION);
        assert_eq!(rows[3]["content"], "other");
    }
    #[test]
    fn aliases_do_not_cross_batches_or_guess_ambiguous_ids() {
        let mut rows = vec![
            batch(vec![
                json!({"id":"a","call_id":"both"}),
                json!({"id":"b","call_id":"both"}),
                json!({"call_id":"single"}),
            ]),
            result("both", json!("ok")),
            json!({"role":"user"}),
            result("a|other", json!("late")),
        ];
        crate::agent::request_tool_rows::align_result_ids(&mut rows);
        assert_eq!(rows[0]["tool_calls"][2]["id"], "single");
        assert_eq!(rows[1]["tool_call_id"], "both");
        assert_eq!(rows[3]["tool_call_id"], "a|other");
    }
    #[test]
    fn keep_image_parts_available_for_routing() {
        let image = json!({"type":"image_url","image_url":{"url":"data:image/png;base64,AAAA"}});
        let mut rows = vec![
            batch(vec![call("a", json!("{"))]),
            result("a", json!([image])),
        ];
        sanitize_tool_call_arguments(&mut rows);
        assert_eq!(rows[1]["content"][0]["text"], CORRUPTION);
        assert_eq!(rows[1]["content"][1], image);
    }
    #[test]
    fn multimodal_marker_does_not_stringify_bytes() {
        let mut rows = vec![
            batch(vec![call("a", json!("{"))]),
            result(
                "a",
                json!({"_multimodal":true,"content":[{"type":"image","data":"hidden"}],"text_summary":"summary"}),
            ),
        ];
        sanitize_tool_call_arguments(&mut rows);
        assert_eq!(rows[1]["content"], format!("{CORRUPTION}\nsummary"));
    }
}

#[cfg(test)]
mod cache_policy_tests {
    use super::{CacheLayout::*, *};
    use prompt_caching::count_cache_markers;
    fn direct() -> Value {
        json!({"provider":"anthropic","base_url":"https://api.anthropic.com/v1","api_mode":"anthropic_messages","model":"claude","static_system_prefix":"rules"})
    }
    fn plan(options: &Value) -> PromptCachePlan {
        plan_cache_sections_for_destination(
            vec![
                json!({"role":"system","content":"rules plus"}),
                json!({"role":"user","content":"question"}),
                json!({"role":"assistant","content":"answer"}),
                json!({"role":"user","content":"next"}),
            ],
            vec![json!({"name":"first"}), json!({"name":"second"})],
            options,
        )
    }
    fn ttl(options: &Value) -> Value {
        plan(options).messages[0]["content"][0]["cache_control"]["ttl"].clone()
    }
    #[test]
    fn native_tool_and_transaction_budget() {
        let p = plan(&direct());
        assert_eq!(count_cache_markers(&p.messages, &p.tools), 4);
        assert!(p.tools[0].get("cache_control").is_none());
        assert_eq!(p.tools[1]["cache_control"]["type"], "ephemeral");
        assert_eq!(p.messages[0]["content"][0]["text"], "rules");
        assert!(p.messages[0]["content"][1].get("cache_control").is_none());
        assert!(p.messages[1]["content"].is_string());
        assert_eq!(
            p.messages[2]["content"][0]["cache_control"]["type"],
            "ephemeral"
        );
    }
    #[test]
    fn proxy_does_not_receive_direct_tool_marker() {
        let mut opt = direct();
        opt["base_url"] = json!("https://api.anthropic.com.example.org/v1");
        let p = plan(&opt);
        assert_eq!(anthropic_prompt_cache_policy(&opt), Native);
        assert_eq!(count_cache_markers(&[], &p.tools), 0);
        assert_eq!(count_cache_markers(&p.messages, &[]), 4);
    }
    #[test]
    fn operator_disable_overrides_every_grant() {
        let mut opt = direct();
        for disable in [
            json!(false),
            Value::Null,
            json!("OFF"),
            json!("disabled"),
            json!("No"),
            json!("none"),
            json!("false"),
        ] {
            opt["config"]["prompt_caching"]["cache_ttl"] = disable;
            assert_eq!(anthropic_prompt_cache_policy(&opt), Disabled);
            let p = plan(&opt);
            assert_eq!(count_cache_markers(&p.messages, &p.tools), 0);
        }
        opt["config"]["prompt_caching"]["cache_ttl"] = json!("1h");
        opt["cache_disabled"] = json!(true);
        assert_eq!(anthropic_prompt_cache_policy(&opt), Disabled);
    }
    #[test]
    fn custom_capability_scoped_to_url_and_exact_model() {
        let mut opt = json!({"provider":"custom:local","base_url":"https://example.org/v1","model":"Alias",
           "config":{"providers":{"local":{"baseUrl":"https://EXAMPLE.org:443/v1/","models":[{"id":"Alias","prompt_caching":true}]}}}});
        assert_eq!(anthropic_prompt_cache_policy(&opt), Disabled);
        opt["config"]["providers"]["local"]["provider"] = json!("custom");
        assert_eq!(anthropic_prompt_cache_policy(&opt), Envelope);
        opt["api_mode"] = json!("anthropic_messages");
        assert_eq!(anthropic_prompt_cache_policy(&opt), Native);
        opt["model"] = json!("alias");
        assert_eq!(anthropic_prompt_cache_policy(&opt), Disabled);
        opt["model"] = json!("Alias");
        opt["base_url"] = json!("https://example.org/v2");
        assert_eq!(anthropic_prompt_cache_policy(&opt), Disabled);
    }
    #[test]
    fn custom_false_precedes_native_default() {
        let mut opt = direct();
        opt["config"] = json!({"providers":{"custom":{"base_url":"https://api.anthropic.com/v1","models":{"claude":{"prompt_caching":false}}}}});
        assert_eq!(anthropic_prompt_cache_policy(&opt), Disabled);
    }
    #[test]
    fn unrelated_transports_never_inherit_markers() {
        for mode in ["bedrock_converse", "codex_responses", "unknown"] {
            let mut opt = direct();
            opt["api_mode"] = json!(mode);
            opt["learned_cache_markers"] = json!(true);
            assert_eq!(anthropic_prompt_cache_policy(&opt), Disabled);
        }
    }
    #[test]
    fn router_checks_host_and_family() {
        let mut opt = json!({"base_url":"https://api.openrouter.ai/v1"});
        for model in [
            "anthropic/Claude-test",
            "moonshotai/kimi-k2",
            "k2.5",
            "k3",
            "vendor/k25",
        ] {
            opt["model"] = json!(model);
            assert_eq!(anthropic_prompt_cache_policy(&opt), Envelope);
        }
        opt["model"] = json!("k30");
        assert_eq!(anthropic_prompt_cache_policy(&opt), Disabled);
        opt["model"] = json!({"default":"Claude"});
        for url in [
            "https://openrouter.ai.example.org",
            "https://openrouter.ai@example.org",
            "https://example.org/openrouter.ai",
        ] {
            opt["base_url"] = json!(url);
            assert_eq!(anthropic_prompt_cache_policy(&opt), Disabled);
        }
    }
    #[test]
    fn learned_then_catalog_then_model() {
        let mut opt = json!({"provider":"custom","inferred_provider":"router","inferred_profile":{"prompt_cache_markers_from_catalog":true},
            "cache_capabilities":{"claude":false},"base_url":"https://openrouter.ai","model":"claude"});
        assert_eq!(anthropic_prompt_cache_policy(&opt), Disabled);
        opt["learned_cache_markers"] = json!(true);
        assert_eq!(anthropic_prompt_cache_policy(&opt), Envelope);
        opt["learned_cache_markers"] = Value::Null;
        opt["inferred_profile"] = Value::Null;
        assert_eq!(anthropic_prompt_cache_policy(&opt), Envelope);
    }
    #[test]
    fn relay_excludes_tool_parts() {
        let opt = json!({"provider":"custom:litellm","model":"claude"});
        let p = plan_cache_sections_for_destination(
            vec![
                json!({"role":"user","content":"q"}),
                json!({"role":"tool","content":"ok"}),
            ],
            vec![],
            &opt,
        );
        assert_eq!(count_cache_markers(&p.messages, &[]), 1);
        assert_eq!(p.messages[1]["content"], "ok");
        assert_eq!(
            anthropic_prompt_cache_policy(
                &json!({"provider":"custom:notlitellm","model":"claude"})
            ),
            Disabled
        );
    }
    #[test]
    fn explicit_tier_and_route_ceiling() {
        let mut opt = direct();
        opt["config"]["prompt_caching"]["cache_ttl"] = json!("1h");
        assert_eq!(ttl(&opt), "1h");
        opt["profile"]["prompt_cache_max_ttl"] = json!("5m");
        assert!(ttl(&opt).is_null());
        opt["config"]["prompt_caching"]["route_ttl_ceilings"]["anthropic"] = json!("1h");
        assert_eq!(ttl(&opt), "1h");
    }
    #[test]
    fn adaptive_tier_uses_last_activity_and_source() {
        let mut opt = direct();
        assert!(ttl(&opt).is_null());
        opt["cache_touch"] = json!({"refreshed_at":1,"now":301});
        assert_eq!(ttl(&opt), "1h");
        opt["cache_touch"]["in_flight"] = json!(2);
        assert!(ttl(&opt).is_null());
        opt["cache_touch"]["requested_ttl"] = json!("1h");
        assert_eq!(ttl(&opt), "1h");
        opt["platform"] = json!("cron");
        assert!(ttl(&opt).is_null());
        opt["platform"] = json!("cli");
        opt["finite_turn"] = json!(true);
        assert!(ttl(&opt).is_null());
    }
    #[test]
    fn unknown_tier_is_short_not_disabled() {
        let mut opt = direct();
        for v in [json!("2h"), json!(0), json!(true)] {
            opt["config"]["prompt_caching"]["cache_ttl"] = v;
            assert_eq!(anthropic_prompt_cache_policy(&opt), Native);
            assert!(ttl(&opt).is_null());
        }
    }
}

#[cfg(test)]
mod wire_cleanup_tests {
    use super::*;
    use crate::agent::agent_runtime_helpers_placeholders::INTERRUPTED_PLACEHOLDER;
    fn frame(id: &str, name: &str) -> Value {
        json!({"role":"assistant","tool_calls":[{"id":id,"function":{"name":name,"arguments":"{}"}}]})
    }
    fn receipt(id: &str, body: &str) -> Value {
        json!({"role":"tool","tool_call_id":id,"content":body})
    }

    #[test]
    fn empty_nonfinal_text_and_blocks() {
        let mut rows = [
            json!({"role":"assistant","content":" \t"}),
            json!({"role":"user","content":[{"type":"text","text":" "}]}),
            json!({"role":"assistant","content":null}),
        ];
        assert_eq!(repair_empty_non_final_messages(&mut rows), 2);
        assert_eq!(rows[0]["content"], INTERRUPTED_PLACEHOLDER);
        assert_eq!(rows[1]["content"], INTERRUPTED_PLACEHOLDER);
        assert!(rows[2]["content"].is_null());
        assert_eq!(repair_empty_non_final_messages(&mut rows), 0);
    }
    #[test]
    fn reasoning_and_replay_are_payload() {
        for field in [
            "reasoning",
            "reasoning_content",
            "reasoning_details",
            "codex_message_items",
            "codex_reasoning_items",
            "tool_calls",
        ] {
            let mut row = json!({"role":"assistant","content":""});
            row[field] = if field == "reasoning_content" {
                json!("text")
            } else {
                json!([{}])
            };
            assert!(!fill_empty_non_final_wire_payload(&mut row, false));
        }
        let mut row = json!({"role":"assistant","content":"","reasoning_content":"  "});
        assert!(fill_empty_non_final_wire_payload(&mut row, false));
    }
    #[test]
    fn nontext_blocks_and_other_roles_survive() {
        let mut rows = vec![
            json!({"role":"user","content":[{"type":"image_url"}]}),
            json!({"role":"tool","content":""}),
            json!({"role":"system","content":""}),
            json!({"role":"assistant","content":[{"type":"text","text":"ok"}]}),
            json!({"role":"user","content":""}),
        ];
        let original = rows.clone();
        assert_eq!(repair_empty_non_final_messages(&mut rows), 0);
        assert_eq!(rows, original);
    }
    #[test]
    fn malformed_call_lists_are_not_payload() {
        for calls in [
            Value::Null,
            json!([]),
            json!({}),
            json!("bad"),
            json!([null,{},{"id":""}]),
        ] {
            let rows = sanitize_api_messages(vec![
                json!({"role":"assistant","tool_calls":calls}),
                json!({"role":"user","content":"next"}),
            ]);
            assert_eq!(rows[0]["content"], INTERRUPTED_PLACEHOLDER);
            assert!(rows[0].get("tool_calls").is_none());
        }
    }
    #[test]
    fn name_repair_follows_call_and_leaves_missing_result_name_absent() {
        for (name, expected) in [
            ("multi_tool_use.parallel", "multi_tool_use_parallel"),
            ("", "invalid_tool_call"),
            ("valid-A_0", "valid-A_0"),
        ] {
            let mut result = receipt("a", "ok");
            result["name"] = json!("old");
            let rows = sanitize_api_messages(vec![
                frame("a", name),
                result,
                frame("b", name),
                receipt("b", "ok"),
            ]);
            assert_eq!(rows[0]["tool_calls"][0]["function"]["name"], expected);
            assert_eq!(rows[1]["name"], expected);
            assert!(rows[3].get("name").is_none());
        }
    }
    #[test]
    fn match_original_names_before_coercion() {
        let mut a = frame("same", "find.file");
        a["tool_calls"]
            .as_array_mut()
            .unwrap()
            .push(frame("same", "find_file")["tool_calls"][0].clone());
        let mut first = receipt("same", "first");
        first["tool_name"] = json!("find.file");
        first["name"] = json!("find.file");
        let mut second = receipt("same", "second");
        second["tool_name"] = json!("find_file");
        let rows = sanitize_api_messages(vec![a, second, first]);
        assert_eq!(rows[2]["content"], "first");
        assert_eq!(rows[2]["name"], "find_file");
        assert_eq!(rows[1]["content"], "second");
        assert_eq!(rows[2]["tool_call_id"], rows[0]["tool_calls"][0]["id"]);
        assert_eq!(rows[1]["tool_call_id"], rows[0]["tool_calls"][1]["id"]);
        assert_eq!(sanitize_api_messages(rows.clone()), rows);
    }
    #[test]
    fn malformed_function_with_id_keeps_its_result() {
        let rows = sanitize_api_messages(vec![
            json!({"role":"assistant","tool_calls":[{"id":"a","function":null}]}),
            receipt("a", "not executed"),
        ]);
        assert_eq!(
            rows[0]["tool_calls"][0]["function"],
            json!({"name":"invalid_tool_call","arguments":"{}"})
        );
        assert_eq!(rows[1]["content"], "not executed");
    }
    #[test]
    fn tool_ids_are_rearmed_between_turns() {
        let rows = sanitize_api_messages(vec![
            frame("x", "first"),
            receipt("x", "one"),
            receipt("x", "duplicate"),
            frame("x", "second"),
            receipt("x", "two"),
        ]);
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[1]["content"], "one");
        assert_eq!(rows[3]["content"], "two");
        assert_eq!(rows[2]["tool_calls"][0]["id"], "x");
    }
    #[test]
    fn out_of_position_results_are_not_attached() {
        let rows = sanitize_api_messages(vec![
            receipt("x", "early"),
            frame("x", "lookup"),
            json!({"role":"user","content":"next"}),
            receipt("x", "late"),
        ]);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1]["tool_call_id"], "x");
        assert!(rows[1]["content"].as_str().unwrap().contains("unavailable"));
        assert_eq!(rows[2]["content"], "next");
    }
    #[test]
    fn incomplete_parallel_results_are_stable() {
        let mut a = frame("c", "third");
        a["tool_calls"].as_array_mut().unwrap().extend([
            frame("b", "second")["tool_calls"][0].clone(),
            frame("a", "first")["tool_calls"][0].clone(),
        ]);
        let rows = sanitize_api_messages(vec![
            a,
            receipt("b", "real"),
            receipt("", "empty"),
            receipt("z", "unrelated"),
        ]);
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[1]["content"], "real");
        assert_eq!(rows[2]["tool_call_id"], "a");
        assert_eq!(rows[3]["tool_call_id"], "c");
        assert_eq!(sanitize_api_messages(rows.clone()), rows);
    }
    #[test]
    fn valid_roles_and_only_valid_roles() {
        let rows = vec![
            json!({"role":"system"}),
            json!({"role":"developer"}),
            json!({"role":"function"}),
            json!({"role":"user","content":"question"}),
            json!({"role":"assistant","content":"answer"}),
        ];
        let mut input = rows.clone();
        input.extend([
            Value::Null,
            json!("text"),
            json!({}),
            json!({"role":"internal"}),
        ]);
        assert_eq!(sanitize_api_messages(input), rows);
    }
}

#[cfg(test)]
mod heal_monitor_tests {
    use super::*;
    use HealLevel::*;

    #[test]
    fn threshold_parsing_matches_config() {
        for (raw, expected) in [
            (json!(" 4 "), 4),
            (Value::Null, 3),
            (json!("no"), 3),
            (json!(false), 0),
            (json!(true), 1),
            (json!(-1), -1),
            (json!(2.9), 2),
        ] {
            assert_eq!(
                heal_escalation_threshold(
                    &json!({"agent":{"sanitizer_heal_escalation_threshold":raw}})
                ),
                expected
            );
        }
        assert_eq!(heal_escalation_threshold(&Value::Null), 3);
    }
    #[test]
    fn no_repair_has_no_counter() {
        let m = HealMonitor::default();
        assert_eq!(m.record("s", 0, 1), None);
        assert!(m.get_sanitizer_heal_stats("s").is_none());
    }
    #[test]
    fn passes_are_distinct_from_message_counts() {
        let m = HealMonitor::default();
        assert_eq!(m.record("s", 10, 3), Some(Warning));
        assert_eq!(m.record("s", 1, 3), Some(Warning));
        assert_eq!(m.record("s", 2, 3), Some(Error));
        assert_eq!(m.record("s", 2, 3), None);
        assert_eq!(
            m.get_sanitizer_heal_stats("s"),
            Some(HealStats {
                heal_events: 4,
                messages_healed: 15,
                escalated: true
            })
        );
        assert!(m
            .consume_pending_sanitizer_heal_notice("s")
            .unwrap()
            .contains("3回"));
        assert!(m.consume_pending_sanitizer_heal_notice("s").is_none());
    }
    #[test]
    fn strict_window_boundary_preserves_totals() {
        let m = HealMonitor::default();
        let t = Instant::now();
        assert_eq!(m.record_at("s", 2, 2, t), Some(Warning));
        assert_eq!(m.record_at("s", 2, 2, t + HEAL_WINDOW), Some(Error));
        assert!(m.consume_pending_sanitizer_heal_notice("s").is_some());
        let next = t + HEAL_WINDOW + Duration::from_nanos(1);
        assert_eq!(m.record_at("s", 1, 2, next), Some(Warning));
        assert_eq!(m.record_at("s", 1, 2, next), Some(Error));
        assert!(m.consume_pending_sanitizer_heal_notice("s").is_none());
        assert_eq!(m.get_sanitizer_heal_stats("s").unwrap().messages_healed, 6);
    }
    #[test]
    fn sparse_events_do_not_accumulate_across_windows() {
        let m = HealMonitor::default();
        let t = Instant::now();
        for i in 0..4 {
            assert_eq!(
                m.record_at("s", 1, 2, t + Duration::from_secs(i * 601)),
                Some(Warning)
            );
        }
        assert!(!m.get_sanitizer_heal_stats("s").unwrap().escalated);
    }
    #[test]
    fn disabled_escalation_still_counts() {
        let m = HealMonitor::default();
        for n in [0, -2, 0, 0] {
            assert_eq!(m.record("s", 1, n), Some(Warning));
        }
        assert!(m.consume_pending_sanitizer_heal_notice("s").is_none());
        assert_eq!(m.get_sanitizer_heal_stats("s").unwrap().heal_events, 4);
    }
    #[test]
    fn pending_notices_are_scoped_and_anonymous_has_fallback() {
        let m = HealMonitor::default();
        m.record("", 1, 1);
        m.record("private-route", 1, 1);
        assert!(m.consume_pending_sanitizer_heal_notice("other").is_none());
        assert!(m.consume_pending_sanitizer_heal_notice("-").is_some());
        assert!(!m
            .consume_pending_sanitizer_heal_notice("private-route")
            .unwrap()
            .contains("private-route"));
    }
    #[test]
    fn lru_eviction_does_not_rearm_or_lose_pending_notices() {
        let m = HealMonitor::default();
        m.record("cold", 1, 1);
        m.record("hot", 1, 2);
        for i in 0..HEAL_CAPACITY - 2 {
            m.record(&i.to_string(), 1, 3);
        }
        m.record("hot", 1, 2);
        m.record("new", 1, 3);
        assert!(m.get_sanitizer_heal_stats("cold").is_none());
        assert!(m.consume_pending_sanitizer_heal_notice("cold").is_some());
        m.record("cold", 1, 1);
        assert!(m.consume_pending_sanitizer_heal_notice("cold").is_none());
        assert!(m.get_sanitizer_heal_stats("cold").unwrap().escalated);
        assert_eq!(m.get_sanitizer_heal_stats("hot").unwrap().heal_events, 2);
        assert_eq!(m.state().windows.len(), HEAL_CAPACITY);
    }
    #[test]
    fn concurrent_recording_and_draining_emits_once() {
        let m = HealMonitor::default();
        let threads: Vec<_> = (0..8)
            .map(|_| {
                let shared = m.clone();
                std::thread::spawn(move || {
                    shared.record("shared", 2, 3);
                    shared.consume_pending_sanitizer_heal_notice("shared")
                })
            })
            .collect();
        assert_eq!(
            threads
                .into_iter()
                .filter_map(|t| t.join().unwrap())
                .count(),
            1
        );
        assert_eq!(
            m.get_sanitizer_heal_stats("shared")
                .unwrap()
                .messages_healed,
            16
        );
    }
    #[test]
    fn overlap_is_reported_until_last_registration_drops() {
        let registry = InFlightTurns::default();
        let a = registry.note_turn_start("private");
        assert!(a.overlap.is_none());
        let b = registry.note_turn_start("private");
        assert!(!b.overlap.as_ref().unwrap().contains("private"));
        drop(a);
        let c = registry.note_turn_start("private");
        assert!(c.overlap.is_some());
        drop(c);
        drop(b);
        assert!(registry.active().is_empty());
        assert!(registry.note_turn_start("private").overlap.is_none());
    }
    #[test]
    fn independent_turns_do_not_conflict() {
        let registry = InFlightTurns::default();
        let _one = registry.note_turn_start("one");
        assert!(registry.note_turn_start("two").overlap.is_none());
    }
}

use super::intent_ack_wording as wording;
use super::turn_final_response::{AckMode, Evidence};

pub fn intent_ack_continuation_mode(mode: &Value, model: &str, api_mode: &str) -> AckMode {
    let enabled = match mode {
        Value::Bool(value) => Some(*value),
        Value::String(name) => match name.to_ascii_lowercase().as_str() {
            "always" | "yes" | "true" | "on" => Some(true),
            "never" | "false" | "off" | "no" => Some(false),
            _ => None,
        },
        Value::Array(patterns) => {
            let lower = model.to_lowercase();
            Some(
                patterns
                    .iter()
                    .filter_map(Value::as_str)
                    .any(|p| lower.contains(&p.to_lowercase())),
            )
        }
        _ => None,
    };
    match enabled {
        Some(true) => AckMode::Enabled,
        None if api_mode == "codex_responses" => AckMode::CodexOnly,
        _ => AckMode::Off,
    }
}

/// A short announcement of further work, excluding requests for user input.
pub fn trailing_continue_intent(text: &str) -> bool {
    let text = text.trim();
    if text.is_empty()
        || text
            .chars()
            .take(TRAILING_CONTINUE_INTENT_MAX_CHARS + 1)
            .count()
            > TRAILING_CONTINUE_INTENT_MAX_CHARS
    {
        return false;
    }
    let plain = wording::unquoted(&text.to_lowercase());
    wording::trailing(&plain) && !wording::waits_in_plain(&plain)
}

/// Synthetic user nudges close the fragment window, but do not create a
/// new user turn for the acknowledgement detector.
pub fn tool_results_this_turn(messages: &[Value]) -> usize {
    messages
        .iter()
        .rev()
        .take_while(|m| m["role"] != "user")
        .filter(|m| m["role"] == "tool")
        .count()
}

pub fn looks_like_degenerate_final(text: &str, user: &Value) -> bool {
    let text = text.trim();
    if text.is_empty()
        || text.chars().take(DEGENERATE_FINAL_MAX_CHARS + 1).count() > DEGENERATE_FINAL_MAX_CHARS
        || text.ends_with(['.', '!', '?', '。', '！', '？'])
    {
        return false;
    }
    if text.starts_with(['?', '!', ',', ';', ':', ')', ']', '}'])
        && text.chars().nth(1).is_some_and(char::is_alphabetic)
    {
        return true;
    }
    text.chars().any(char::is_alphabetic)
        && !text.chars().any(|c| c.is_ascii_alphanumeric())
        && !super::turn_response_intake::coerce_content_text(user)
            .chars()
            .any(|c| !c.is_ascii() && c.is_alphabetic())
}

/// Local settings for a single model route. Processes are names only, never
/// loaded or started by the detector.
#[derive(Clone, Debug)]
pub struct ContinuationPolicy {
    pub ack_mode: AckMode,
    pub stall_guards: bool,
    pub has_tools: bool,
    pub processes: Vec<String>,
}

impl Default for ContinuationPolicy {
    fn default() -> Self {
        Self {
            ack_mode: AckMode::Off,
            stall_guards: true,
            has_tools: true,
            processes: vec![],
        }
    }
}

impl ContinuationPolicy {
    pub fn from_options(options: &Value, config: &Value) -> Self {
        let setting = |key: &str| {
            options["config"]["agent"]
                .get(key)
                .unwrap_or(&config["agent"][key])
        };
        let mut processes = Vec::new();
        let profiles = options["profiles"]
            .as_array()
            .into_iter()
            .flatten()
            .chain(std::iter::once(&options["profile"]));
        for p in profiles.filter(|p| p["auth_type"] == "external_process") {
            processes.extend(
                [&p["name"], &p["process_command"]]
                    .into_iter()
                    .chain(p["aliases"].as_array().into_iter().flatten())
                    .filter_map(Value::as_str)
                    .map(str::to_owned),
            );
        }
        Self {
            ack_mode: intent_ack_continuation_mode(
                setting("intent_ack_continuation"),
                options["model"].as_str().unwrap_or(""),
                options["api_mode"].as_str().unwrap_or(""),
            ),
            stall_guards: setting("stall_guards").as_bool().unwrap_or(true),
            has_tools: options["tool_choice"] != "none",
            processes,
        }
    }

    /// Pass only the visible answer, or an already approved public projection.
    /// Never infer promotion from private reasoning fields in the model reply.
    pub fn evidence(
        &self,
        user: &Value,
        uid: &str,
        text: &str,
        messages: &[Value],
        promoted: bool,
    ) -> Evidence {
        let mut e = Evidence {
            has_tools: self.has_tools,
            disable_stall_guards: !self.stall_guards,
            ack_mode: self.ack_mode,
            ..Evidence::default()
        };
        let text = text.trim();
        let enabled = self.ack_mode != AckMode::Off;
        let stall = self.stall_guards && self.has_tools;
        if text.is_empty() || (!stall && !enabled) {
            return e;
        }
        let len = text.chars().take(1201).count();
        if len > 1200 && !promoted {
            return e;
        }
        if self.stall_guards
            && enabled
            && len <= DEGENERATE_FINAL_MAX_CHARS
            && tool_results_this_turn(messages) > 0
        {
            e.degenerate_after_tools = looks_like_degenerate_final(text, user);
        }
        let plan = stall && promoted && wording::promoted_plan(text);
        if len > 1200 && !plan {
            return e;
        }
        if !enabled && !plan && len > TRAILING_CONTINUE_INTENT_MAX_CHARS {
            return e;
        }
        let plain = wording::unquoted(&text.to_lowercase());
        let trailing =
            stall && len <= TRAILING_CONTINUE_INTENT_MAX_CHARS && wording::trailing(&plain);
        if !trailing && !plan && !e.degenerate_after_tools && !enabled {
            return e;
        }
        if wording::waits_in_plain(&plain) {
            e.degenerate_after_tools = false;
            return e;
        }
        e.trailing_intent = trailing || plan;
        if !enabled
            || !self.has_tools
            || len > 1200
            || e.trailing_intent
            || e.degenerate_after_tools
        {
            return e;
        }
        let start = super::turn_context::reanchor_current_turn_user_idx(messages, user, uid)
            .map_or(0, |i| i + 1);
        if messages[start..].iter().any(|m| m["role"] == "tool") {
            return e;
        }
        e.intermediate_ack = wording::announces_action(&plain, &self.processes);
        if e.intermediate_ack {
            let input = super::turn_response_intake::coerce_content_text(user).to_lowercase();
            e.workspace =
                input.contains('/') || wording::workspace(&input) || wording::workspace(&plain);
        }
        e
    }
}

#[cfg(test)]
mod continuation_policy_tests {
    use super::*;
    fn enabled() -> ContinuationPolicy {
        ContinuationPolicy {
            ack_mode: AckMode::Enabled,
            ..ContinuationPolicy::default()
        }
    }
    #[test]
    fn auto_is_route_specific() {
        for mode in [Value::Null, json!("auto"), json!("unknown"), json!(1)] {
            assert_eq!(
                intent_ack_continuation_mode(&mode, "m", "codex_responses"),
                AckMode::CodexOnly
            );
            assert_eq!(
                intent_ack_continuation_mode(&mode, "m", "chat_completions"),
                AckMode::Off
            );
        }
    }
    #[test]
    fn booleans_override_route() {
        for value in [
            json!(true),
            json!("always"),
            json!("YES"),
            json!("true"),
            json!("on"),
        ] {
            assert_eq!(
                intent_ack_continuation_mode(&value, "", ""),
                AckMode::Enabled
            );
        }
        for value in [
            json!(false),
            json!("never"),
            json!("No"),
            json!("FALSE"),
            json!("off"),
        ] {
            assert_eq!(
                intent_ack_continuation_mode(&value, "", "codex_responses"),
                AckMode::Off
            );
        }
    }
    #[test]
    fn model_substrings_ignore_case_and_non_strings() {
        let list = json!([true, 42, "Demo"]);
        assert_eq!(
            intent_ack_continuation_mode(&list, "x-DEMO-v1", ""),
            AckMode::Enabled
        );
        assert_eq!(
            intent_ack_continuation_mode(&list, "42", "codex_responses"),
            AckMode::Off
        );
    }
    #[test]
    fn local_options_override_individual_settings() {
        let p = ContinuationPolicy::from_options(
            &json!({"config":{"agent":{"intent_ack_continuation":true}},"tool_choice":"none"}),
            &json!({"agent":{"intent_ack_continuation":false,"stall_guards":false}}),
        );
        assert_eq!(p.ack_mode, AckMode::Enabled);
        assert!(!p.has_tools && !p.stall_guards);
    }
    #[test]
    fn only_process_profiles_supply_aliases() {
        let p = ContinuationPolicy::from_options(
            &json!({"profiles":[{"name":"api"}],
            "profile":{"auth_type":"external_process","name":"demo","aliases":["alias"],"process_command":"bin"}}),
            &Value::Null,
        );
        assert_eq!(p.processes, ["demo", "bin", "alias"]);
    }
    #[test]
    fn multimodal_workspace_uses_only_text() {
        let input = json!([{"type":"image_url","image_url":{"url":"https://example.invalid/a"}}]);
        let test = |input: &Value| {
            enabled()
                .evidence(input, "", "I'll inspect it.", &[], false)
                .workspace
        };
        assert!(!test(&input));
        assert!(test(&json!([{"type":"text","text":"src/lib.rs"}])));
    }
    #[test]
    fn actual_user_boundary_ignores_prior_tool_work() {
        let rows = json!([{"role":"tool"},{"role":"user","content":"go"}]);
        assert!(
            enabled()
                .evidence(
                    &json!("go"),
                    "",
                    "I'll check.",
                    rows.as_array().unwrap(),
                    false
                )
                .intermediate_ack
        );
    }
    #[test]
    fn repeated_user_input_bound_by_uid() {
        let rows = json!([{"role":"user","content":"go","message_uid":"a"},{"role":"tool"},{"role":"user","content":"go","message_uid":"b"}]);
        let ack = |uid| {
            enabled()
                .evidence(
                    &json!("go"),
                    uid,
                    "I'll check.",
                    rows.as_array().unwrap(),
                    false,
                )
                .intermediate_ack
        };
        assert!(!ack("a") && ack("b") && !ack("missing"));
    }
    #[test]
    fn nudge_ends_fragment_window_only() {
        let mut rows = vec![
            json!({"role":"user","content":"go"}),
            json!({"role":"tool"}),
            Value::Null,
            json!({"role":"tool"}),
        ];
        assert_eq!(tool_results_this_turn(&rows), 2);
        rows.push(json!({"role":"user","content":"Continue"}));
        assert_eq!(tool_results_this_turn(&rows), 0);
        assert!(
            !enabled()
                .evidence(&json!("go"), "", "I'll test.", &rows, false)
                .intermediate_ack
        );
    }
    #[test]
    fn short_legitimate_answers() {
        for text in [
            "42",
            "€12.50",
            "SQLite",
            "report.csv",
            "你好。",
            "Done.",
            ":8080",
            "/tmp",
            ";;",
            "the",
            "-1",
            "🙂",
            "",
        ] {
            assert!(!looks_like_degenerate_final(text, &json!("go")), "{text}");
        }
    }
    #[test]
    fn short_fragments_require_evidence() {
        for text in ["пар", "?warming up", ":hello", "]bad", ";bad"] {
            assert!(looks_like_degenerate_final(text, &json!("go")));
            assert!(
                !enabled()
                    .evidence(&json!("go"), "", text, &[], false)
                    .degenerate_after_tools
            );
            assert!(
                enabled()
                    .evidence(&json!("go"), "", text, &[json!({"role":"tool"})], false)
                    .degenerate_after_tools
            );
        }
    }
    #[test]
    fn multilingual_prompt_preserves_short_answer() {
        let input = json!([{"type":"text","text":"確認して"}]);
        assert!(!looks_like_degenerate_final("はい", &input));
        assert!(!looks_like_degenerate_final("да", &json!("ответ")));
        assert!(looks_like_degenerate_final("?broken", &input));
    }
    #[test]
    fn fragment_limit_counts_chars() {
        assert!(looks_like_degenerate_final(&"木".repeat(24), &Value::Null));
        assert!(!looks_like_degenerate_final(&"木".repeat(25), &Value::Null));
    }
    #[test]
    fn promoted_only_and_no_overall_length_cap() {
        let s = format!("{}。I need to read the log.", "調査".repeat(800));
        let p = ContinuationPolicy::default();
        assert!(p.evidence(&Value::Null, "", &s, &[], true).trailing_intent);
        assert!(!p.evidence(&Value::Null, "", &s, &[], false).trailing_intent);
    }
    #[test]
    fn independent_switches() {
        let mut p = ContinuationPolicy::default();
        assert!(
            p.evidence(&Value::Null, "", "I'll now check.", &[], false)
                .trailing_intent
        );
        p.stall_guards = false;
        assert!(
            !p.evidence(&Value::Null, "", "I'll now check.", &[], false)
                .trailing_intent
        );
        p.ack_mode = AckMode::Enabled;
        assert!(
            p.evidence(&Value::Null, "", "I'll check.", &[], false)
                .intermediate_ack
        );
    }
    #[test]
    fn handoff_veto_includes_promoted_plan() {
        for text in [
            "Please confirm. I need to check.",
            "I'll now wait for approval.",
            "I'll check if you approve.",
        ] {
            let e = enabled().evidence(&Value::Null, "", text, &[], true);
            assert!(!e.trailing_intent && !e.intermediate_ack, "{text}");
        }
    }
    #[test]
    fn ack_length_boundary() {
        let s = format!("I'll test. {}", "x".repeat(1189));
        assert!(
            enabled()
                .evidence(&Value::Null, "", &s, &[], false)
                .intermediate_ack
        );
        assert!(
            !enabled()
                .evidence(&Value::Null, "", &format!("{s}x"), &[], false)
                .intermediate_ack
        );
    }
}
