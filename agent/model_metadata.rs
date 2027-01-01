//! Distinguish the output allowance for one call from a model's context size.
use regex_lite::Regex;
use std::sync::LazyLock;

const DIRECT: &[&str] = &[
    r"exceeds model(?:'s)? maximum output tokens\s*\(?\s*([0-9]+)",
    r"max_tokens\s*:\s*[0-9]+\s*>\s*([0-9]+)\s*,?\s*which is the maximum allowed number of output tokens",
    r"range of max_tokens should be\s*\[\s*[0-9]+\s*,\s*([0-9]+)\s*\]",
    r"available_tokens[:\s]+([0-9]+)",
    r"available\s+tokens[:\s]+([0-9]+)",
    r"output limit (?:of|is)\s*([0-9]+)",
    r"supports at most\s+([0-9]+)\s*(?:completion\s+)?tokens",
    r"(?:max_tokens|max_completion_tokens) is limited to\s*([0-9]+)",
    r"available_tokens\s*=\s*([0-9]+)\s*$",
];
static LIMITS: LazyLock<Vec<Regex>> =
    LazyLock::new(|| DIRECT.iter().map(|s| Regex::new(s).unwrap()).collect());
static WINDOW: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"maximum context length is ([0-9]+)").unwrap());
static TEXT_TOOLS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"\(([0-9]+)\s+of text input,\s*([0-9]+)\s+of tool input,\s*[0-9]+\s+in the output\)",
    )
    .unwrap()
});
static SPLIT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\(([0-9]+)\s+(?:tokens\s+)?in (?:the messages|your prompt|the prompt)\s*[;,]\s*[0-9]+\s+(?:tokens\s+)?(?:in|for) the completion\)").unwrap()
});
static CHARACTERS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"prompt contains ([0-9]+)\s*character").unwrap());
static WINDOW_TOKENS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"maximum context length is ([0-9]+)\s*token").unwrap());
static MINIMUM_INPUT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"prompt contains (?:at least )?([0-9]+)\s*input tokens").unwrap());
static REQUESTED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"requested ([0-9]+)\s*output tokens").unwrap());
static SGLANG_LIMIT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"maximum context length of ([0-9]+)\s*token").unwrap());
static SGLANG_INPUT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"([0-9]+)\s*tokens from the input messages").unwrap());

fn number(re: &Regex, text: &str) -> Option<u64> {
    re.captures(text)?.get(1)?.as_str().parse().ok()
}
fn remaining(limit: u64, input: u64) -> Option<u64> {
    limit.checked_sub(input).filter(|n| *n > 0)
}
fn split(text: &str) -> Option<u64> {
    remaining(number(&WINDOW, text)?, number(&SPLIT, text)?)
}
fn sglang(text: &str) -> Option<(u64, u64)> {
    Some((number(&SGLANG_LIMIT, text)?, number(&SGLANG_INPUT, text)?))
}
fn cap_signal(text: &str) -> bool {
    let has = |s: &str| text.contains(s);
    (has("max_tokens")
        && (has("available_tokens")
            || has("available tokens")
            || has("maximum allowed number of output tokens")))
        || (has("maximum context length")
            && (has("in the output")
                || has("in the completion")
                || has("for the completion")
                || (has("requested") && has("output tokens"))))
        || has("range of max_tokens should be")
        || (has("exceeds model") && has("maximum output tokens"))
        || has("output limit")
        || (has("max_tokens is too large") && has("supports at most"))
        || (has("tokens from the input messages") && has("tokens for the completion"))
        || has("limited to")
}

/// Return the provider's available output, before the local safety margin.
pub fn parse_available_output_tokens_from_error(message: &str) -> Option<u64> {
    let lower = message.to_ascii_lowercase();
    let text = lower.as_str();
    if !cap_signal(text) {
        return None;
    }
    if let Some(cap) = LIMITS
        .iter()
        .filter_map(|re| number(re, text))
        .find(|n| *n > 0)
    {
        return Some(cap);
    }
    if let (Some(limit), Some(parts)) = (number(&WINDOW, text), TEXT_TOOLS.captures(text)) {
        let prompt = parts[1]
            .parse::<u64>()
            .ok()?
            .checked_add(parts[2].parse().ok()?)?;
        return remaining(limit, prompt);
    }
    if let Some(n) = split(text) {
        return Some(n);
    }
    if let Some((limit, input)) = sglang(text) {
        return remaining(limit, input);
    }
    let limit = number(&WINDOW_TOKENS, text)?;
    if let Some(chars) = number(&CHARACTERS, text) {
        return remaining(limit, chars.div_ceil(3));
    }
    let input = number(&MINIMUM_INPUT, text)?;
    let available = remaining(limit, input)?;
    // Some vLLM servers state only a lower bound for the input. Reducing
    // by a single token each time would never converge in a short turn.
    if text.contains("at least") {
        if let Some(out) = number(&REQUESTED, text).filter(|n| *n > 0) {
            if available >= out - 1 {
                return Some((out / 2).max(1));
            }
        }
    }
    Some(available)
}

pub fn is_output_cap_error(message: &str) -> bool {
    let text = message.to_ascii_lowercase();
    if split(&text).is_some() {
        return true;
    }
    let any = |phrases: &[&str]| phrases.iter().any(|p| text.contains(*p));
    any(&[
        "max_tokens",
        "max_output_tokens",
        "max_completion_tokens",
        "tokens for the completion",
    ]) && (cap_signal(&text)
        || any(&[
            "should be",
            "less than or equal",
            "must be",
            "maximum allowed number of output tokens",
        ])
        || (text.contains("requested") && text.contains("output tokens")))
        && !any(&[
            "prompt is too long",
            "prompt too long",
            "input is too long",
            "input token",
            "prompt length",
            "prompt contains",
            "reduce the length",
        ])
        && sglang(&text).is_none_or(|(limit, input)| input < limit)
}

use super::{
    media_input, message_metadata as metadata,
    reasoning_carriers::{active_keys, CarrierKeys},
    replayed_reasoning as replay,
};
use serde_json::{json, Value};

/// Dense East Asian ranges cost one token per scalar. Estimate remaining
/// text from UTF-8 bytes, rounding the aggregate once.
pub fn estimate_tokens_rough(text: &str) -> usize {
    if text.is_ascii() {
        return text.len().div_ceil(4);
    }
    let mut bytes = text.len();
    let mut dense = 0;
    for c in text.chars() {
        if matches!(c as u32,0x1100..=0x11ff|0x2e80..=0x9fff|0xa960..=0xa97f|0xac00..=0xd7af|0xf900..=0xfaff|0xff00..=0xffef)
        {
            bytes -= c.len_utf8();
            dense += 1;
        }
    }
    dense + bytes.div_ceil(4)
}
fn image(v: &Value) -> bool {
    matches!(
        v["type"].as_str(),
        Some("image" | "input_image" | "image_url")
    )
}
fn images(v: &Value) -> usize {
    v.as_array()
        .into_iter()
        .flatten()
        .filter(|p| image(p))
        .count()
}
fn image_count(row: &Value) -> usize {
    let content = &row["content"];
    let mut count = images(content)
        + images(&row["output"])
        + row["_anthropic_content_blocks"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|p| p["type"] == "image")
            .count();
    if content["_multimodal"] == true {
        count += content["content"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|p| matches!(p["type"].as_str(), Some("image" | "image_url")))
            .count();
    }
    count
}
fn media_shadow(parts: &[Value]) -> Value {
    Value::Array(
        parts
            .iter()
            .map(|part| {
                if image(part) {
                    json!({"type":part["type"],"image":"[stripped]"})
                } else if part["type"]
                    .as_str()
                    .is_some_and(|s| media_input::AUDIO_PART_TYPES.contains(&s))
                {
                    json!({"type":part["type"],"audio":"[stripped]"})
                } else {
                    part.clone()
                }
            })
            .collect(),
    )
}
fn unpriced(key: &str, keys: &CarrierKeys) -> bool {
    metadata::persistence_only(key)
        || matches!(
            key,
            metadata::REQUEST_REASONING_TOKENS
                | metadata::DATA_USE
                | "_anthropic_content_blocks"
                | "anthropic_content_blocks"
                | "reasoning_details"
                | "extra_content"
                | "bedrock_content_blocks"
        )
        || keys.opaque.iter().chain(&keys.text).any(|s| s == key)
}
fn wire_shadow(row: &Value, keys: &CarrierKeys, stale: bool) -> Value {
    let Some(fields) = row.as_object() else {
        return row.clone();
    };
    let override_content = matches!(row["role"].as_str(), Some("assistant" | "user"))
        && !row["content"].is_array()
        && row["api_content"].as_str().is_some_and(|v| !v.is_empty());
    let duplicate = row["reasoning_content"]
        .as_str()
        .is_some_and(|v| !v.trim().is_empty());
    let mut shadow = json!({});
    for (k, v) in fields {
        if unpriced(k, keys)
            || (stale && matches!(k.as_str(), "reasoning" | "reasoning_content"))
            || (duplicate && k == "reasoning")
        {
            continue;
        }
        match k.as_str() {
            "api_content" if override_content => shadow["content"] = v.clone(),
            "api_content" => {}
            "content" if override_content => {}
            "content" if v["_multimodal"] == true => {
                shadow[k] = json!(v["text_summary"].as_str().unwrap_or_default())
            }
            "content" | "output" if v.is_array() => shadow[k] = media_shadow(v.as_array().unwrap()),
            "codex_reasoning_items" => shadow[k] = replay::strip_opaque_replay_items(v),
            "encrypted_content" => shadow[k] = json!(""),
            _ => shadow[k] = v.clone(),
        }
    }
    shadow
}
pub struct RequestEstimator<'a> {
    pub image_cost: usize,
    pub keys: CarrierKeys,
    pub clips: Option<&'a media_input::ClipDurations>,
}
impl Default for RequestEstimator<'_> {
    fn default() -> Self {
        Self {
            image_cost: super::compaction::context_accounting::current_image_token_cost(),
            keys: Default::default(),
            clips: None,
        }
    }
}
impl RequestEstimator<'_> {
    fn message(&self, row: &Value, stale: bool) -> usize {
        let shadow = wire_shadow(row, &self.keys, stale);
        let audio = self.clips.map_or_else(
            || media_input::audio_context_tokens(row),
            |clips| clips.audio_context_tokens(row),
        );
        estimate_tokens_rough(&shadow.to_string())
            .saturating_add(image_count(row).saturating_mul(self.image_cost))
            .saturating_add(audio)
            .saturating_add(replay::codex_reasoning_replay_tokens(row))
    }
    pub fn message_token_weights(&self, rows: &[Value], charge_stale: bool) -> Vec<usize> {
        let newest = rows.iter().rposition(|m| m["role"] == "assistant");
        rows.iter()
            .enumerate()
            .map(|(i, row)| {
                self.message(
                    row,
                    !charge_stale && Some(i) != newest && row["role"] == "assistant",
                )
            })
            .collect()
    }
    pub fn estimate_messages(&self, rows: &[Value], charge_stale: bool) -> usize {
        self.message_token_weights(rows, charge_stale)
            .into_iter()
            .fold(0, usize::saturating_add)
    }
    pub fn estimate_request(
        &self,
        rows: &[Value],
        system: &str,
        tools: &[Value],
        charge_stale: bool,
    ) -> usize {
        self.estimate_messages(rows, charge_stale)
            .saturating_add(estimate_tokens_rough(system))
            .saturating_add(estimate_tools_tokens_rough(tools))
    }
    pub fn native_anthropic_weights(&self, rows: &[Value]) -> Vec<usize> {
        let fate = thinking_fates(rows);
        rows.iter()
            .zip(fate)
            .map(|(row, disposition)| {
                if row["role"] != "assistant" {
                    return self.message(row, false);
                }
                let (shadow, replayed) = native_row(row, disposition);
                self.message(&shadow, false).saturating_add(replayed)
            })
            .collect()
    }
}
pub fn estimate_tools_tokens_rough(tools: &[Value]) -> usize {
    let mut chars = 0usize;
    for tool in tools.iter().filter(|v| v.is_object()) {
        let f = if tool["function"].is_object() {
            &tool["function"]
        } else {
            tool
        };
        for key in ["name", "description"] {
            chars = chars.saturating_add(f[key].as_str().map_or(0, |s| s.chars().count()));
        }
        let n = if f["parameters"].is_null() {
            2
        } else {
            f["parameters"].to_string().chars().count()
        };
        chars = chars.saturating_add(n);
    }
    chars.div_ceil(4)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Thinking {
    Keep,
    Demote,
    Drop,
}

fn orphaned(rows: &[Value], i: usize) -> bool {
    use super::anthropic_message_convert::sanitize_tool_id;
    let Some(calls) = rows[i]["tool_calls"].as_array().filter(|a| !a.is_empty()) else {
        return false;
    };
    let results = rows[i + 1..]
        .iter()
        .take_while(|v| v["role"] == "tool")
        .map(|v| sanitize_tool_id(v["tool_call_id"].as_str().unwrap_or_default()))
        .collect::<std::collections::HashSet<_>>();
    calls
        .iter()
        .filter(|v| v.is_object())
        .any(|v| !results.contains(&sanitize_tool_id(v["id"].as_str().unwrap_or_default())))
}
// Native adapters merge adjacent assistant rows. A lost tool result
// invalidates the group's signature, leaving only the readable text.
fn thinking_fates(rows: &[Value]) -> Vec<Thinking> {
    let mut fate = vec![Thinking::Keep; rows.len()];
    let mut head = None;
    for (i, row) in rows.iter().enumerate() {
        match row["role"].as_str() {
            None | Some("system") => continue,
            Some("assistant") => {
                let first = *head.get_or_insert(i);
                if orphaned(rows, i) {
                    fate[first] = Thinking::Demote;
                }
                if first != i {
                    fate[i] = Thinking::Drop;
                }
            }
            _ => head = None,
        }
    }
    fate
}
fn native_row(row: &Value, fate: Thinking) -> (Value, usize) {
    let mut shadow = json!({"role":"assistant"});
    for k in [
        "content",
        "tool_calls",
        "reasoning_content",
        "cache_control",
    ] {
        if let Some(v) = row.get(k) {
            shadow[k] = v.clone();
        }
    }
    if row["api_content"].as_str().is_some_and(|s| !s.is_empty()) {
        shadow["content"] = row["api_content"].clone();
    }
    let (_, blocks) = super::anthropic_message_convert::assistant_replay_carrier(row);
    if !blocks.is_empty() {
        shadow.as_object_mut().unwrap().remove("reasoning_content");
    }
    let mut signed = false;
    let mut readable = 0usize;
    for b in blocks {
        if b["type"] == "thinking" {
            signed |= b["signature"].as_str().is_some_and(|v| !v.is_empty());
            readable = readable.saturating_add(estimate_tokens_rough(
                b["thinking"].as_str().unwrap_or_default(),
            ));
        } else if b["type"] == "redacted_thinking" {
            signed = true;
        }
    }
    let price = match fate {
        Thinking::Drop => 0,
        Thinking::Keep if signed => replay::signed_thinking_replay_tokens(row, readable),
        _ => readable,
    };
    (shadow, price)
}

pub(crate) fn for_route(rows: &[Value], options: &Value) -> usize {
    let estimate = RequestEstimator {
        keys: active_keys(options),
        ..Default::default()
    };
    if options["api_mode"] == "anthropic_messages"
        && super::anthropic_thinking_policy::native_anthropic_preserves_prior_thinking(
            options["base_url"].as_str().unwrap_or_default(),
            options["model"].as_str().unwrap_or_default(),
        )
    {
        estimate
            .native_anthropic_weights(rows)
            .into_iter()
            .fold(0, usize::saturating_add)
    } else {
        let echo = options["reasoning_pad"] == true || options["api_mode"] != "codex_responses";
        estimate.estimate_messages(rows, echo)
    }
}
pub(crate) fn request_input(request: &Value, options: &Value) -> usize {
    let Some(rows) = request["messages"].as_array() else {
        return super::chat_completion_helpers::estimate_request_context_tokens(request);
    };
    let tools = request["tools"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    for_route(rows, options).saturating_add(estimate_tools_tokens_rough(tools))
}

crate::hermes_cli::config::readers! {
    Cfg {
        context_length,
    }
    Config {
        moa,
    }
}

pub const ORDERED_GROK_EFFORT_CAPABLE_PREFIXES: &[&str] = &[
    "grok-3-mini",
    "grok-4.20-multi-agent",
    "grok-4.3",
    "grok-4.5",
    "grok-4.6",
];

pub fn matches_local_hosts(value: &str) -> bool {
    matches!(value, "localhost" | "127.0.0.1" | "::1" | "0.0.0.0")
}

pub fn prefix_boundary_matched_key_prefixes(value: &str) -> bool {
    ["solar-"].iter().any(|part| value.starts_with(part))
}

pub const ORDERED_CONTEXT_LENGTH_KEYS: &[&str] = &[
    "context_length",
    "context_window",
    "context_size",
    "max_context_length",
    "max_position_embeddings",
    "max_model_len",
    "max_input_tokens",
    "max_sequence_length",
    "max_seq_len",
    "n_ctx_train",
    "n_ctx",
    "ctx_size",
];

pub fn suffix_container_local_suffixes(value: &str) -> bool {
    [".docker.internal", ".containers.internal", ".lima.internal"]
        .iter()
        .any(|part| value.ends_with(part))
}

pub const ORDERED_CODEX_900K_SNAPSHOT_BASES: &[&str] = &[
    "gpt-5.6-sol",
    "gpt-5.6-terra",
    "gpt-5.6-luna",
    "gpt-6-sol",
    "gpt-6-luna",
];

pub fn matches_anthropic_fast_mode_models(value: &str) -> bool {
    matches!(
        value,
        "claude-opus-4-8"
            | "claude-opus-5"
            | "claude-opus-5-5"
            | "claude-fable-5-2"
            | "claude-mythos-5-2"
    )
}

pub fn matches_pre_catalog_stale_keys(value: &str) -> bool {
    matches!(
        value,
        "minimax-m3"
            | "muse-spark-1.3"
            | "muse-spark"
            | "grok-4.3"
            | "grok-4.6"
            | "grok-4.7"
            | "grok-4-fast"
            | "grok-4.20"
            | "claude-haiku-5"
            | "gpt-5.6"
            | "qwen3.6-plus"
            | "deepseek-flash"
            | "deepseek-v4.1-flash"
            | "deepseek-v4-flash"
            | "deepseek-v4-pro"
            | "deepseek-chat"
            | "deepseek-reasoner"
    )
}

pub const ORDERED_TOKEN_RATE_FIELDS: &[&str] = &[
    "prompt",
    "completion",
    "cache_read",
    "cache_write",
    "cache_write_1h",
];

crate::native::patterns::compiled!(
    OLLAMA_TAG_PATTERN,
    r#"(?i)\A(?:^(\d+\.?\d*b|latest|stable|q\d|fp?\d|instruct|chat|coder|vision|text))"#
);

crate::native::patterns::compiled!(
    COMPLETION_SPLIT_PATTERN,
    r#"\((\d+)\s+(?:tokens\s+)?in (?:the messages|your prompt|the prompt)\s*[;,]\s*(\d+)\s+(?:tokens\s+)?(?:in|for) the completion\)"#
);

crate::native::patterns::compiled!(CODEX_900K_SNAPSHOT_PATTERN, r#"^\d{4}-\d{2}-\d{2}$"#);

crate::native::inputs::fields! {
    Metadata {
        pricing,
    }
    Msg {
        anthropic_content_blocks ["_anthropic_content_blocks"],
        content,
        output,
        reasoning_content,
        role,
    }
    Payload {
        data => [],
        max_tokens,
        metadata,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Content {
        content,
        multimodal ["_multimodal"],
    }
    Data {
        capabilities,
        context_lengths || {},
        models,
        parameters => "",
    }
    Entry {
        context_length,
    }
    Item {
        context_window,
        max_context_window,
        slug,
    }
    Model {
        canonical_slug => "",
        context_length => 128000,
        loaded_instances => [],
        pricing => {},
        top_provider => {},
    }
    Part {
        type_field ["type"],
    }
    Tool {
        function,
        name,
    }
}

pub const MODEL_CACHE_TTL: usize = 3600;
pub const ENDPOINT_MODEL_CACHE_TTL: usize = 300;
pub const ENDPOINT_PROBE_TTL_SECONDS: f64 = 3600.0;
pub const ENDPOINT_PROBE_FAILURE_TTL_SECONDS: f64 = 300.0;
pub const ENDPOINT_BLACKHOLE_TTL_SECONDS: f64 = 30.0;
pub const LOCAL_PROBE_DISK_TTL_SECONDS: f64 = 300.0;
pub const MINIMUM_CONTEXT_LENGTH: usize = 64_000;
pub const LOCAL_CTX_PROBE_TTL_SECONDS: f64 = 30.0;
pub const BEDROCK_PROBE_FAILURE_TTL_SECONDS: f64 = 300.0;
pub const CODEX_EXTENDED_CONTEXT_CAP: usize = 900_000;
pub const CHARS_PER_TOKEN: usize = 4;
pub const TOOLS_TOKENS_CACHE_MAX: usize = 256;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Config {
        moa || {},
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Inferred {
        ollama ["ollama"],
    }
    Key {
        context_length ["context_length"],
    }
    Line {
        num_ctx ["num_ctx"],
    }
    Lower {
        moonshot ["moonshot"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Model {
        key_or_id ["key", "id"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Agg {
        model || "",
        provider || "",
    }
    Cfg {
        context_length,
    }
    Document {
        context_lengths || {},
    }
    Fn {
        name,
    }
    Inst {
        config => {},
    }
    Matched {
        context_length,
        meta || {},
    }
    Model {
        key,
    }
    Msg {
        api_content,
    }
    Normalized {
        unit,
    }
    Rt {
        base_url => "",
        provider,
    }
    Src {
        description || "",
        n_ctx,
        name || "",
        parameters || {},
    }
}

crate::native::inputs::assign! {
    Shadow {
        set_content ["content"],
    }
}

crate::native::inputs::normalized! {
    Agg {
        model_strip ["model"] trim true true => "",
        provider_strip ["provider"] trim true true => "",
    }
}

#[cfg(test)]
mod provider_accounting_tests {
    use super::*;
    use crate::agent::turn_request_assembly::assemble_api_request;
    fn weights(rows: &[Value]) -> Vec<usize> {
        RequestEstimator::default().message_token_weights(rows, true)
    }
    #[test]
    fn byte_rounding_and_dense_ranges() {
        for (s, n) in [
            ("", 0),
            (" ", 1),
            ("abcd", 1),
            ("abcde", 2),
            ("🙂", 1),
            ("🙂🙂", 2),
            ("αβγ", 2),
            ("تجربة", 3),
            ("русский", 4),
            ("日本語", 3),
            ("かな", 2),
            ("カタカナ", 4),
            ("한글", 2),
            ("１２", 2),
            ("日a日b日c日d", 5),
        ] {
            assert_eq!(estimate_tokens_rough(s), n, "{s}");
        }
        for (a, b) in [
            (0x1100, 0x11ff),
            (0x2e80, 0x9fff),
            (0xa960, 0xa97f),
            (0xac00, 0xd7af),
            (0xf900, 0xfaff),
            (0xff00, 0xffef),
        ] {
            for i in [a, b] {
                let s = char::from_u32(i).unwrap().to_string().repeat(4);
                assert_eq!(estimate_tokens_rough(&s), 4);
            }
        }
    }
    #[test]
    fn copies_and_persistent_keys() {
        let original = json!({"role":"assistant","display_metadata":{"other":"x","reasoning_tokens":35},"content":"ok"});
        let mut row = original.clone();
        metadata::prepare_accounting_copy(&mut row);
        assert_eq!(metadata::stamped_reasoning_tokens(&row), 35);
        assert!(row.get("display_metadata").is_none());
        metadata::drop_request_reasoning_tokens(std::slice::from_mut(&mut row));
        assert_eq!(row, json!({"role":"assistant","content":"ok"}));
        assert_eq!(original["display_metadata"]["other"], "x");
        for raw in [json!(-1), json!(0), json!("99"), json!(true), json!(1.25)] {
            let mut r = original.clone();
            r[metadata::REQUEST_REASONING_TOKENS] = raw;
            assert_eq!(metadata::stamped_reasoning_tokens(&r), 0);
        }
        let mut row = original;
        for n in [1, 20, 0, -3, i64::MAX] {
            metadata::stamp_reasoning_tokens(&mut row, n);
            assert_eq!(metadata::stamped_reasoning_tokens(&row), n.max(0) as usize);
            assert_eq!(row["display_metadata"]["other"], "x");
        }
    }
    #[test]
    fn replay_rates_and_stamps() {
        let mut r = json!({"role":"assistant","codex_reasoning_items":[
            {"type":"reasoning","encrypted_content":"A".repeat(135)},
            {"type":"reasoning","encrypted_content":"B".repeat(160),"_issuer_kind":"xai_responses"},
            {"type":"compaction","encrypted_content":"C".repeat(10000)}
        ]});
        assert_eq!(replay::codex_reasoning_replay_tokens(&r), 110);
        metadata::stamp_reasoning_tokens(&mut r, 50);
        assert_eq!(replay::codex_reasoning_replay_tokens(&r), 50);
        let shadow = wire_shadow(&r, &Default::default(), false);
        for v in shadow["codex_reasoning_items"].as_array().unwrap() {
            assert_eq!(v["encrypted_content"], "");
        }
        assert_eq!(
            replay::codex_reasoning_replay_tokens(&r["codex_reasoning_items"][1]),
            100
        );
        r["role"] = json!("user");
        assert_eq!(replay::codex_reasoning_replay_tokens(&r), 0);
        assert_eq!(
            replay::codex_reasoning_replay_tokens(&r["codex_reasoning_items"][2]),
            0
        );
    }
    #[test]
    fn checkpoint_and_receipt_are_unpriced_without_reasoning() {
        for row in [
            json!({"type":"compaction","encrypted_content":"A".repeat(100000)}),
            json!({"role":"assistant","display_metadata":{"reasoning_tokens":50000},"codex_reasoning_items":[{"type":"compaction","encrypted_content":"x".repeat(30000)}]}),
            json!({"role":"assistant","display_metadata":{"reasoning_tokens":50000},"codex_reasoning_items":[{},null]}),
        ] {
            assert_eq!(replay::codex_reasoning_replay_tokens(&row), 0);
            assert!(weights(&[row])[0] < 50);
        }
    }
    #[test]
    fn only_nonempty_sidecars_displace_text() {
        for role in ["user", "assistant", "tool", "system"] {
            for sidecar in [
                json!("sent"),
                json!(""),
                Value::Null,
                json!({"text":"sent"}),
            ] {
                for content in [json!("kept"), json!([{"type":"text","text":"kept"}])] {
                    let row = json!({"role":role,"api_content":sidecar,"content":content});
                    let shadow = wire_shadow(&row, &Default::default(), false);
                    let wins = matches!(role, "user" | "assistant")
                        && !content.is_array()
                        && sidecar == "sent";
                    assert_eq!(
                        shadow["content"],
                        if wins {
                            sidecar.clone()
                        } else {
                            content.clone()
                        }
                    );
                    assert!(shadow.get("api_content").is_none());
                    assert_eq!(row["content"], content);
                }
            }
        }
    }
    #[test]
    fn stale_reasoning_only_leaves_newest_assistant() {
        let rows = [
            json!({"role":"assistant","reasoning":"x".repeat(400)}),
            json!({"role":"tool","content":"tool"}),
            json!({"role":"assistant","reasoning_content":"x".repeat(400)}),
            json!({"role":"user","content":"go"}),
        ];
        let kept = weights(&rows);
        let reduced = RequestEstimator::default().message_token_weights(&rows, false);
        assert!(kept[0] > reduced[0] + 95);
        assert_eq!(kept[1..], reduced[1..]);
        let row = json!({"role":"assistant","reasoning_content":"a","reasoning":"x".repeat(1000)});
        assert!(weights(&[row])[0] < 50);
    }
    #[test]
    fn opaque_custom_and_persistence_fields_are_not_text() {
        let options = json!({"profile":{"message_carrier_opaque":"trace_blob","message_carrier_text":"trace_text"}});
        let mut row = json!({"role":"assistant","content":"hi"});
        let base = for_route(std::slice::from_ref(&row), &options);
        for key in [
            "trace_blob",
            "trace_text",
            "timestamp",
            "_db_row_snapshot",
            "_row_id",
            "display_metadata",
            "_canonical_row",
            "message_uid",
            "_tool_call_uid",
            "_turn_token",
            "_merged_turn_spans",
            "display_kind",
            "extra_content",
            "reasoning_details",
            "bedrock_content_blocks",
            "_replayed_reasoning_tokens",
        ] {
            row[key] = json!("大".repeat(1000));
            assert_eq!(
                for_route(std::slice::from_ref(&row), &options),
                base,
                "{key}"
            );
        }
    }
    #[test]
    fn flat_image_and_audio_costs() {
        let e = RequestEstimator {
            image_cost: 192,
            ..Default::default()
        };
        for field in ["content", "output"] {
            for t in ["image", "input_image", "image_url"] {
                let mut row = json!({field:[{"type":t,"data":"123"}]});
                let base = e.message(&row, false);
                assert!((192..230).contains(&base));
                row[field][0]["data"] = json!("A".repeat(40000));
                assert_eq!(e.message(&row, false), base);
                row[field] = json!([{"type":"audio","audio_url":"A".repeat(96000)}]);
                assert!((90..130).contains(&e.message(&row, false)));
            }
        }
        let row = json!({"content":{"_multimodal":true,"text_summary":"ok","content":[{"type":"image_url","image_url":"A".repeat(30000)}]},"_anthropic_content_blocks":[{"type":"image"}]});
        assert!((384..400).contains(&e.message(&row, false)));
    }
    #[test]
    fn host_audio_durations_and_image_calibration() {
        let part = json!({"type":"audio","file_id":"a"});
        let row = json!({"content":[part,{"type":"image_url","image_url":"data:"}]});
        let mut clips = media_input::ClipDurations::default();
        clips.remember(&part, 20.);
        let base = RequestEstimator {
            image_cost: 1,
            ..Default::default()
        }
        .message(&row, false);
        let calibrated = RequestEstimator {
            image_cost: 100,
            clips: Some(&clips),
            ..Default::default()
        };
        assert_eq!(calibrated.message(&row, false), base + 299);
    }
    fn signed() -> Value {
        json!({"role":"assistant","content":"ok","display_metadata":{"reasoning_tokens":900},
            "reasoning_content":"x".repeat(8000),
            "anthropic_content_blocks":[{"type":"thinking","thinking":"abcd","signature":"s".repeat(1000)}]})
    }
    #[test]
    fn native_signed_thinking_is_counted_once() {
        let mut row = signed();
        let opt = json!({"api_mode":"anthropic_messages","base_url":"https://api.anthropic.com","model":"claude-opus-4-6"});
        let n = for_route(std::slice::from_ref(&row), &opt);
        assert!((900..930).contains(&n), "{n}");
        assert_eq!(native_row(&row, Thinking::Keep).1, 900);
        assert_eq!(native_row(&row, Thinking::Demote).1, 1);
        assert_eq!(native_row(&row, Thinking::Drop).1, 0);
        row["anthropic_content_blocks"] = json!([{"type":"redacted_thinking","data":"private"}]);
        assert_eq!(native_row(&row, Thinking::Keep).1, 900);
        assert_eq!(native_row(&row, Thinking::Demote).1, 0);
    }
    #[test]
    fn native_assistant_group_and_orphans() {
        use Thinking::*;
        let mut call = signed();
        call["tool_calls"] = json!([{"id":"c"}]);
        let reply = json!({"role":"tool","tool_call_id":"c"});
        let system = json!({"role":"system"});
        assert_eq!(thinking_fates(&[call.clone(), reply.clone()]), [Keep, Keep]);
        assert_eq!(
            thinking_fates(&[call.clone(), system.clone(), reply.clone()]),
            [Demote, Keep, Keep]
        );
        assert_eq!(
            thinking_fates(&[signed(), system, call.clone()]),
            [Demote, Keep, Drop]
        );
        assert_eq!(
            thinking_fates(&[signed(), call.clone(), reply, signed()]),
            [Keep, Drop, Keep, Keep]
        );
        assert_eq!(
            thinking_fates(&[call, json!({"role":"tool","tool_call_id":"other"})]),
            [Demote, Keep]
        );
    }
    #[test]
    fn tools_count_both_schema_shapes_and_round_once() {
        let plain = json!({"name":"x","description":"a","parameters":{}});
        let nested = json!({"type":"function","function":plain});
        assert_eq!(
            estimate_tools_tokens_rough(&[plain.clone(), nested.clone(), Value::Null]),
            2
        );
        let req = json!({"messages":[{"role":"user","content":"go"}],"tools":[nested]});
        let rows = req["messages"].as_array().unwrap();
        let e = RequestEstimator::default();
        assert_eq!(
            request_input(&req, &Value::Null),
            e.estimate_messages(rows, true) + 1
        );
        assert_eq!(
            e.estimate_request(rows, "世界", &[plain], true),
            e.estimate_messages(rows, true) + 3
        );
    }
    #[test]
    fn assembly_retains_anchor_and_hides_local_counters() {
        let row = json!({"role":"assistant","content":"ok","display_metadata":{"reasoning_tokens":450},"codex_reasoning_items":[{"encrypted_content":"x".repeat(135)}]});
        let history = vec![row, json!({"role":"user","content":"go"})];
        let plan = assemble_api_request(
            &history,
            &[],
            &json!({"anchored_context_tokens":20,"retry_hint":"再要求"}),
        );
        assert_eq!(plan.request_pressure_tokens, 23);
        assert!(plan.approx_tokens >= 450);
        assert_eq!(plan.total_chars, plan.approx_tokens * 4);
        let wire = json!(plan.api_messages).to_string();
        assert!(!wire.contains("reasoning_tokens") && !wire.contains("display_metadata"));
        assert_eq!(history[0]["display_metadata"]["reasoning_tokens"], 450);
    }
    #[test]
    fn observed_count_is_a_floor_unless_anchored() {
        let rows = [json!({"role":"user","content":"hello"})];
        for (opts, n) in [
            (json!({"observed_input_tokens":8192}), 8192),
            (
                json!({"observed_input_tokens":8192,"anchored_context_tokens":40}),
                40,
            ),
        ] {
            assert_eq!(
                assemble_api_request(&rows, &[], &opts).request_pressure_tokens,
                n
            );
        }
    }
    #[test]
    fn very_large_counts_saturate() {
        let row = json!({"role":"assistant","display_metadata":{"reasoning_tokens":u64::MAX},"codex_reasoning_items":[{"encrypted_content":"x".repeat(135)}]});
        assert_eq!(
            RequestEstimator::default().estimate_request(&[row], "system", &[json!({})], true),
            usize::MAX
        );
    }
}

#[cfg(test)]
mod provider_limit_tests {
    use super::*;
    #[test]
    fn direct_limits() {
        for (msg, expected) in [
            (
                "max_tokens exceeds model's maximum output tokens (8192)",
                8192,
            ),
            (
                "max_tokens: 9000 > 8192, which is the maximum allowed number of output tokens",
                8192,
            ),
            ("range of max_tokens should be [1, 32768]", 32768),
            ("max_tokens must be below available_tokens: 99", 99),
            ("max_tokens > available tokens 234", 234),
            ("max_tokens exceeds output limit of 8192", 8192),
            (
                "max_tokens is too large; model supports at most 4096 completion tokens",
                4096,
            ),
            ("max_completion_tokens is limited to 500", 500),
            ("max_tokens is limited to 2048", 2048),
            ("max_tokens > available_tokens = 33", 33),
        ] {
            assert_eq!(
                parse_available_output_tokens_from_error(msg),
                Some(expected),
                "{msg}"
            );
            assert_eq!(
                parse_available_output_tokens_from_error(&msg.to_uppercase()),
                Some(expected)
            );
            assert!(is_output_cap_error(msg), "{msg}");
        }
    }
    #[test]
    fn excludes_quota_and_unrelated_counters() {
        for msg in [
            "",
            "limit is 3000",
            "output limit of 0",
            "available_tokens: 33",
            "limited to 5 requests, attempt = 3",
            "max_tokens exceeds model's maximum output tokens 9999999999999999999999999",
            "maximum context length is 1000 tokens",
            "prompt too long, max_tokens must be set",
            "rate limit 429",
            "max_tokens > available_tokens, status = 400",
        ] {
            assert_eq!(parse_available_output_tokens_from_error(msg), None, "{msg}");
        }
    }
    #[test]
    fn subtracts_both_text_and_tools() {
        for (prompt, tools, expected) in [
            (600u64, 100, Some(300)),
            (999, 0, Some(1)),
            (900, 100, None),
            (1001, 0, None),
            (u64::MAX, 1, None),
        ] {
            let msg=format!("Maximum context length is 1000 tokens ({prompt} of text input, {tools} of tool input, 888 in the output)");
            assert_eq!(
                parse_available_output_tokens_from_error(&msg),
                expected,
                "{msg}"
            );
        }
    }
    #[test]
    fn split_prompts() {
        for src in ["the messages", "your prompt", "the prompt"] {
            for prep in ["in", "for"] {
                for sep in [",", ";"] {
                    let msg=format!("maximum context length is 4096 tokens (3048 tokens in {src}{sep} 3000 tokens {prep} the completion)");
                    assert_eq!(
                        parse_available_output_tokens_from_error(&msg),
                        Some(1048),
                        "{msg}"
                    );
                    assert!(is_output_cap_error(&msg));
                }
            }
        }
    }
    #[test]
    fn approximate_prompts_and_lower_bounds() {
        for (prompt, expected) in [
            ("prompt contains 31 characters", Some(89)),
            ("prompt contains 300 characters", None),
            ("prompt contains 25 input tokens", Some(75)),
            ("prompt contains at least 20 input tokens", Some(40)),
            ("prompt contains at least 21 input tokens", Some(40)),
            ("prompt contains at least 22 input tokens", Some(78)),
            ("prompt contains at least 100 input tokens", None),
            ("prompt contains 103 input tokens", None),
        ] {
            let msg = format!(
                "maximum context length is 100 tokens; {prompt}; requested 80 output tokens"
            );
            assert_eq!(
                parse_available_output_tokens_from_error(&msg),
                expected,
                "{msg}"
            );
        }
    }
    #[test]
    fn only_positive_sglang_remainder_is_an_output_problem() {
        for (tokens, n) in [(40, Some(60)), (99, Some(1)), (100, None), (125, None)] {
            let msg=format!("maximum context length of 100 tokens, {tokens} tokens from the input messages, 100 tokens for the completion");
            assert_eq!(parse_available_output_tokens_from_error(&msg), n);
            assert_eq!(is_output_cap_error(&msg), n.is_some());
        }
    }
}
