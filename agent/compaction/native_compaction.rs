use super::{assembly::fresh_compaction_message_copy, row_kinds::is_summary_carrier};
use crate::session_rules::checkpoints::{is_compaction_item, is_usable_checkpoint};
use serde_json::{json, Value};
use std::collections::HashSet;
pub const LOCAL_TRIGGER_SAFETY_MARGIN: u64 = 8192;
pub const DEFAULT_COMPACT_THRESHOLD: u64 = 200000;
pub const RETAINED_USER_MESSAGE_TOKEN_BUDGET: usize = 64000;
pub const RETAINED_SUMMARY_TOKEN_BUDGET: usize = 32000;
pub const NATIVE_COMPACTION_CHECKPOINT_NOTICE: &str =
    "[Context compacted natively by the Responses API — encrypted compaction checkpoint attached.]";
fn string<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_default().trim()
}
fn truth(v: &Value) -> bool {
    v == true
        || v == 1
        || matches!(
            v.as_str()
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase()
                .as_str(),
            "true" | "yes" | "on" | "1"
        )
}
fn positive(v: &Value) -> Option<u64> {
    v.as_u64()
        .or_else(|| v.as_str()?.trim().parse().ok())
        .filter(|&n| n > 0)
}
pub fn native_compaction_settings(cfg: &Value) -> (Value, Option<u64>) {
    let mode = match cfg.get("codex_responses_native") {
        None => json!("auto"),
        Some(v)
            if v.as_str()
                .is_some_and(|s| s.trim().eq_ignore_ascii_case("auto")) =>
        {
            json!("auto")
        }
        Some(v) => json!(truth(v)),
    };
    (mode, positive(&cfg["codex_responses_compact_threshold"]))
}
pub fn apply_live_compaction_settings(agent: &mut Value, cfg: &Value) {
    let (mode, threshold) = native_compaction_settings(cfg);
    agent["compression_enabled"] = json!(cfg.get("enabled").is_none_or(truth));
    agent["compression_checkpoint_required"] = json!(truth(&cfg["checkpoint_required"]));
    agent["codex_responses_native_compaction"] = mode;
    agent["codex_responses_compact_threshold"] = json!(threshold);
}
fn official(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    let Some((host, path)) = rest.split_once('/') else {
        return false;
    };
    let path = path.split(['?', '#']).next().unwrap_or_default();
    scheme.eq_ignore_ascii_case("https")
        && matches!(
            host.to_ascii_lowercase().as_str(),
            "chatgpt.com" | "chatgpt.com:443"
        )
        && (path == "backend-api/codex" || path.starts_with("backend-api/codex/"))
}
pub fn is_codex_compaction_route(a: &Value) -> bool {
    a["api_mode"] == "codex_responses"
        && string(a, "provider").eq_ignore_ascii_case("openai-codex")
        && official(string(a, "base_url"))
}
pub fn native_compaction_enabled(a: &Value) -> bool {
    let mode = &a["codex_responses_native_compaction"];
    a["_native_compaction_rejected"] != true
        && (mode == true || (mode == "auto" && is_codex_compaction_route(a)))
}
pub fn is_native_compaction_model(a: &Value) -> bool {
    let model = string(a, "model");
    !model.is_empty()
        && if string(a, "provider").eq_ignore_ascii_case("openai-codex") {
            official(string(a, "base_url"))
        } else {
            model.to_lowercase().contains("gpt-5.6")
        }
}
pub fn is_direct_openai_route(url: &str, codex: bool) -> bool {
    codex
        || url.split_once("://").is_some_and(|(_, s)| {
            s.split(['/', ':', '?', '#'])
                .next()
                .unwrap_or_default()
                .eq_ignore_ascii_case("api.openai.com")
                && !s.split('/').next().unwrap_or_default().contains('@')
        })
}
pub fn resolve_native_compaction_capabilities(a: &Value, codex: bool) -> Value {
    let url = string(a, "base_url");
    json!({"native_compaction":is_native_compaction_model(a)&&((url.is_empty()&&string(a,"provider").eq_ignore_ascii_case("openai"))||is_direct_openai_route(url,codex))})
}
pub fn resolve_compact_threshold(configured: Option<u64>, local: Option<u64>) -> u64 {
    let configured = configured.filter(|n| *n > 0);
    let Some(n) = local.filter(|n| *n > 0) else {
        return configured.unwrap_or(DEFAULT_COMPACT_THRESHOLD);
    };
    let upper = if n > LOCAL_TRIGGER_SAFETY_MARGIN {
        n - LOCAL_TRIGGER_SAFETY_MARGIN
    } else {
        n * 4 / 5
    };
    configured.unwrap_or(upper).min(upper).max(1024)
}
pub fn native_compaction_context_management(
    a: &Value,
    codex: bool,
    xai: bool,
    endpoint: Option<bool>,
) -> Option<Value> {
    if a["runtime_capabilities"].is_object()
        && a["runtime_capabilities"]["native_compaction"] != true
        || !native_compaction_enabled(a)
        || a["compression_enabled"] == false
        || a["compression_checkpoint_required"] == true
        || xai
        || endpoint == Some(false)
        || !is_native_compaction_model(a)
    {
        return None;
    }
    if a["capabilities"]["openai_native_compaction"] != true
        && !is_direct_openai_route(string(a, "base_url"), codex)
    {
        return None;
    }
    let threshold = resolve_compact_threshold(
        positive(&a["codex_responses_compact_threshold"]),
        positive(&a["context_compressor"]["threshold_tokens"]),
    );
    Some(json!([{"type":"compaction","compact_threshold":threshold}]))
}
pub fn is_native_compaction_rejection(error: &str, status: Option<u16>) -> bool {
    let s = error.to_lowercase();
    status.is_none_or(|n| n == 400)
        && (s.contains("context_management") || s.contains("compact_threshold"))
        && [
            "unknown",
            "unsupported",
            "invalid",
            "unexpected",
            "not permitted",
            "not allowed",
            "unrecognized",
            "extra field",
            "no such",
            "bad request",
            "not supported",
        ]
        .iter()
        .any(|&m| s.contains(m))
}
pub fn merge_interim_reasoning_items(prior: &[Value], new: &[Value]) -> Vec<Value> {
    let keep = !new.iter().any(is_usable_checkpoint);
    prior
        .iter()
        .filter(|&v| {
            keep && is_compaction_item(v)
                || matches!(
                    string(v, "type"),
                    "reasoning_deadline"
                        | "current_time_reminder"
                        | "clock_call"
                        | "clock_call_output"
                ) && !new
                    .iter()
                    .any(|n| n == v || (!string(n, "id").is_empty() && n["id"] == v["id"]))
        })
        .chain(new)
        .cloned()
        .collect()
}
fn payloads(rows: &[Value]) -> HashSet<&str> {
    rows.iter()
        .filter_map(|v| v["codex_reasoning_items"].as_array())
        .flatten()
        .filter(|i| is_usable_checkpoint(i))
        .filter_map(|v| v["encrypted_content"].as_str())
        .collect()
}
pub fn has_new_native_compaction_checkpoint(before: &[Value], after: &[Value]) -> bool {
    !payloads(after).is_subset(&payloads(before))
}
pub fn build_compacted_messages(rows: &[Value], items: &[Value]) -> Vec<Value> {
    let mut out: Vec<_> = rows.iter().map(fresh_compaction_message_copy).collect();
    for row in &mut out {
        if let Some(arr) = row
            .get_mut("codex_reasoning_items")
            .and_then(Value::as_array_mut)
        {
            arr.retain(|i| !is_compaction_item(i));
        }
    }
    if let Some(m) = out.iter_mut().rev().find(|m| m["role"] == "assistant") {
        let mut combined = items.to_vec();
        if let Some(old) = m["codex_reasoning_items"].as_array() {
            combined.extend_from_slice(old);
        }
        m["codex_reasoning_items"] = Value::Array(combined);
    } else {
        out.push(json!({"role":"assistant","content":NATIVE_COMPACTION_CHECKPOINT_NOTICE,"codex_reasoning_items":items}));
    }
    out
}
pub fn try_native_manual_compaction(
    a: &Value,
    rows: &[Value],
    dispatch: impl FnOnce(&[Value]) -> Result<Value, String>,
) -> Result<Option<Vec<Value>>, String> {
    if native_compaction_context_management(a, is_codex_compaction_route(a), false, None).is_none()
    {
        return Ok(None);
    }
    let response = dispatch(rows)?;
    if !string(&response, "status").eq_ignore_ascii_case("completed") {
        return Ok(None);
    }
    let items: Vec<_> = response["output"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|i| is_usable_checkpoint(i))
        .cloned()
        .collect();
    if items.is_empty() {
        return Ok(None);
    }
    let compacted = build_compacted_messages(rows, &items);
    Ok(has_new_native_compaction_checkpoint(rows, &compacted).then_some(compacted))
}
fn content_text(content: &Value) -> String {
    if let Some(s) = content.as_str() {
        return s.into();
    }
    let mut out = vec![];
    for p in content.as_array().into_iter().flatten() {
        if let Some(s) = p.as_str().or_else(|| {
            ["text", "input_text", "output_text"]
                .iter()
                .find_map(|k| p[*k].as_str().filter(|s| !s.is_empty()))
        }) {
            out.push(s.trim());
        }
        if let Some(s) = p["metadata"]["text"].as_str() {
            out.push(s.trim());
        }
    }
    out.join(" ")
}
fn cost(text: &str) -> usize {
    text.len().div_ceil(4).max(1)
}
fn truncate(text: &str, budget: usize, tail: bool) -> &str {
    let bytes = budget.saturating_mul(4).min(text.len());
    if tail {
        let mut i = text.len() - bytes;
        while !text.is_char_boundary(i) {
            i += 1
        }
        &text[i..]
    } else {
        let mut i = bytes;
        while !text.is_char_boundary(i) {
            i -= 1
        }
        &text[..i]
    }
}

pub fn prune_pre_checkpoint_items(
    items: &[Value],
    mut user_budget: usize,
    mut summary_budget: usize,
    retain: bool,
    sources: &[Value],
    delegated: bool,
) -> Vec<Value> {
    let Some(last) = items.iter().rposition(is_usable_checkpoint) else {
        return items.to_vec();
    };
    let mut first = last;
    while first > 0 && is_usable_checkpoint(&items[first - 1]) {
        first -= 1;
    }
    let sources = if sources.len() == items.len() {
        sources
    } else {
        &[]
    };
    let brief = if delegated {
        (0..first)
            .find(|&i| {
                items[i]["role"] == "user"
                    && sources
                        .get(i)
                        .is_some_and(|s| s["_delegated_brief"] == true)
            })
            .or_else(|| items[..first].iter().position(|r| r["role"] == "user"))
    } else {
        None
    };
    let mut seen = HashSet::new();
    let mut kept = vec![];
    for i in (0..first).rev() {
        let item = &items[i];
        let src = sources.get(i).filter(|s| retain && is_summary_carrier(s));
        if src.is_none() && item.get("type").is_some_and(|v| v != "message") {
            continue;
        }
        let candidate = src.unwrap_or(item);
        let text = content_text(if candidate["content"].is_null() {
            &candidate["output_text"]
        } else {
            &candidate["content"]
        });
        if retain && is_summary_carrier(candidate) {
            let n = cost(&text);
            if !text.trim().is_empty() && n <= summary_budget && seen.insert(text.clone()) {
                summary_budget -= n;
                kept.push(if src.is_some(){json!({"type":"message","role":if candidate["role"]=="user"{"user"}else{"assistant"},"content":text})}else{item.clone()});
            }
            continue;
        }
        if item["role"] != "user" || user_budget == 0 {
            continue;
        }
        let parts = item["content"].as_array();
        if text.trim().is_empty()
            && !parts.is_some_and(|a| {
                a.iter()
                    .any(|p| p["type"] == "input_image" && !string(p, "image_url").is_empty())
            })
        {
            continue;
        }
        let pure = parts.filter(|a| {
            !a.is_empty()
                && a.iter()
                    .all(|p| p["type"] == "input_text" && p["text"].is_string())
        });
        let n: usize = pure
            .map(|a| {
                a.iter()
                    .map(|p| cost(p["text"].as_str().unwrap_or_default()))
                    .sum()
            })
            .unwrap_or_else(|| cost(&text));
        if n <= user_budget {
            kept.push(item.clone());
            user_budget -= n;
            continue;
        }
        let tail = brief == Some(i);
        let mut row = item.clone();
        if let Some(s) = item["content"].as_str() {
            row["content"] = json!(truncate(s, user_budget, tail));
        } else if let Some(parts) = pure {
            let mut out = vec![];
            for j in 0..parts.len() {
                let mut p = parts[if tail { parts.len() - 1 - j } else { j }].clone();
                let s = p["text"].as_str().unwrap_or_default();
                let n = cost(s);
                if n > user_budget {
                    let trunc = truncate(s, user_budget, tail);
                    if !trunc.is_empty() {
                        let value = json!(trunc);
                        p["text"] = value;
                        out.push(p);
                    }
                    break;
                }
                out.push(p);
                user_budget -= n;
            }
            if tail {
                out.reverse();
            }
            row["content"] = Value::Array(out);
        } else {
            user_budget = 0;
            continue;
        }
        if !content_text(&row["content"]).trim().is_empty() {
            kept.push(row);
        }
        user_budget = 0;
    }
    let mut out = items[first..=last].to_vec();
    out.extend(kept.into_iter().rev());
    out.extend_from_slice(&items[last + 1..]);
    out
}

crate::hermes_cli::config::readers! {
    Cfg {
        codex_responses_native => "auto",
        codex_responses_compact_threshold,
    }
}

crate::native::inputs::fields! {
    Msg {
        codex_reasoning_items,
    }
    RespKwargs {
        input || [],
        model,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Item {
        content,
        id,
        output_text,
        role,
        type_field ["type"],
    }
    Part {
        image_url,
        input_text,
        metadata,
        output_text,
        text,
    }
    Row {
        role,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Capabilities {
        native_compaction => false,
    }
    PartMeta {
        text,
    }
    Source {
        content,
        delegated_brief ["_delegated_brief"],
        role,
    }
}

crate::native::inputs::required! {
    Item {
        encrypted_content,
    }
    Part {
        image_url,
        text,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Item {
        output_text ["output_text"],
        type_field ["type"],
    }
    Text {
        compact_threshold ["compact_threshold"],
        context_management ["context_management"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Part {
        text_or_input_text_or_output_text ["text", "input_text", "output_text"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        codex_responses_compact_threshold,
        codex_responses_native => "auto",
    }
    Compression {
        checkpoint_required,
        enabled => true,
    }
    Ev {
        type_field ["type"],
    }
}

crate::native::inputs::edits! {
    RespKwargs {
        pop_context_management remove ["context_management"] => null,
    }
}

crate::native::inputs::assign! {
    RespKwargs {
        set_input ["input"],
    }
}

crate::native::inputs::checks! {
    Item {
        role_is_user ["role"] eq => "user",
        type_is_not_message ["type"] ne => "message",
    }
    Part {
        type_is_input_text ["type"] eq => "input_text",
    }
    Row {
        role_is_not_user ["role"] ne => "user",
    }
}

crate::native::inputs::normalized! {
    Part {
        type_field_strip_lower ["type"] trim_lower true true => "",
    }
}
