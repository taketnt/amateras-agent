//! Explicit manual compression preparation. Preview never calls the summary provider.
use super::session_policy::{decode, PolicyResult};
use crate::hermes_cli::partial_compress as shared;
use serde_json::{json, Value};
#[derive(Clone, Debug)]
pub struct CompressRequest {
    pub preview: bool,
    pub partial: bool,
    pub keep_last: usize,
    pub focus_topic: Option<String>,
}
pub fn compress_request(payload: &Value) -> PolicyResult<CompressRequest> {
    let obj = payload.as_object().ok_or("invalid_params")?;
    if obj
        .keys()
        .any(|k| !matches!(k.as_str(), "focus" | "preview" | "partial" | "keep_last"))
    {
        return Err("unsupported_compress_options");
    }
    let focus = match obj.get("focus") {
        None | Some(Value::Null) => "",
        Some(v) => v.as_str().ok_or("invalid_params")?,
    };
    let mut r = CompressRequest {
        preview: false,
        partial: false,
        keep_last: 2,
        focus_topic: None,
    };
    if obj.keys().all(|k| k == "focus") {
        let (cleaned, preview, aggressive) = shared::extract_compress_flags(focus);
        if aggressive {
            return Err("unsupported_compress_options");
        }
        r.preview = preview;
        (r.partial, r.keep_last, r.focus_topic) = shared::parse_partial_compress_args(&cleaned);
    } else {
        if let Some(v) = obj.get("preview") {
            r.preview = v.as_bool().ok_or("invalid_params")?;
        }
        if let Some(v) = obj.get("partial") {
            r.partial = v.as_bool().ok_or("invalid_params")?;
        }
        if let Some(v) = obj.get("keep_last") {
            r.keep_last = v
                .as_u64()
                .filter(|n| (1..=100).contains(n))
                .ok_or("invalid_params")? as usize;
        }
        if !focus.is_empty() {
            r.focus_topic = Some(focus.into());
        }
    }
    Ok(r)
}
pub fn split_history<'a>(messages: &'a [Value], r: &CompressRequest) -> (&'a [Value], &'a [Value]) {
    if r.partial {
        shared::split_history_for_partial_compress(messages, r.keep_last)
    } else {
        messages.split_at(messages.len())
    }
}
pub fn compress_preview_fields(messages: &[Value], r: &CompressRequest, tokens: usize) -> Value {
    let report = shared::summarize_compress_preview(
        messages,
        r.partial,
        r.keep_last,
        r.focus_topic.as_deref(),
        tokens,
    );
    json!({"status":"preview","lines":report["lines"],"head_count":report["head_count"],"tail_count":report["tail_count"],"message_count":report["total"]})
}
pub fn prepare_compress(
    payload: &Value,
    prepared: &Value,
    history: &[Value],
    api_mode: &str,
    estimate: impl Fn(&[Value]) -> usize,
    summarize: impl FnOnce(&[Value], &CompressRequest) -> PolicyResult<Vec<Value>>,
) -> PolicyResult<Value> {
    let r = compress_request(payload)?;
    let policy = &prepared["snapshot"]["receipt"]["policy"];
    let cfg = decode(policy, "config_json")?;
    if cfg["compression"]["checkpoint_required"] == true {
        return Err("compression_checkpoint_required");
    }
    if api_mode == "codex_app_server" {
        return Err("runtime_coordination_required");
    }
    let messages: Vec<_> = history
        .iter()
        .filter(|m| matches!(m["role"].as_str(), Some("user" | "assistant" | "tool")))
        .cloned()
        .collect();
    let before = estimate(&messages);
    if r.preview {
        return Ok(compress_preview_fields(&messages, &r, before));
    }
    let (head, tail) = split_history(&messages, &r);
    let mut compressed = summarize(head, &r)?;
    if !compressed.iter().any(|m| m["_compressed_summary"] == true) {
        return Ok(
            json!({"status":"noop","summary":{"before_tokens":before,"after_tokens":before,"messages_removed":0}}),
        );
    }
    // Keep opaque provider-specific labels on separate turns. The shared
    // join combines the public data-use requirements on text boundaries.
    if let (Some(last), Some(first)) = (compressed.last(), tail.first()) {
        if last["role"] == first["role"] && last["_data_use"] != first["_data_use"] {
            compressed.push(json!({"role":"assistant","content":""}));
        }
    }
    let compressed = shared::rejoin_compressed_head_and_tail(compressed, tail);
    let after = estimate(&compressed);
    let mut out = prepared.clone();
    out["summary"] = json!({"before_tokens":before,"after_tokens":after,
        "messages_removed":messages.len() as i64-compressed.len() as i64,
        "before_messages":messages.len(),"after_messages":compressed.len()});
    out["messages"] = json!(compressed);
    out["post_compaction"] = if policy["safe_mode"] == true {
        Value::Null
    } else {
        out["summary"].clone()
    };
    Ok(out)
}

crate::hermes_cli::config::readers! {
    Config {
        compression,
        custom_providers,
        model,
        compression_model_thresholds ["compression", "model_thresholds"],
    }
    ModelCfg {
        context_length,
    }
}

crate::native::inputs::fields! {
    Options {
        checkpoint_required,
        min_tail_user_messages => 1,
        protect_first_n => 3,
        protect_last_n => 20,
    }
    Payload {
        keep_last => 2,
        partial => false,
        preview => false,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        system_prompt || "",
        tool_names || "null",
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Config {
        compression || {},
    }
    Runtime {
        base_url || "",
        provider || "",
    }
}

crate::native::inputs::required! {
    ModelCfg {
        context_length,
    }
    Prepared {
        messages,
        post_compaction,
        snapshot,
    }
    Result {
        previous_target_session_id,
        target_session_id,
    }
    Snapshot {
        receipt,
        target,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        custom_providers,
        model,
    }
    ModelCfg {
        context_length,
    }
}

crate::native::inputs::checks! {
    Options {
        has_checkpoint_required ["checkpoint_required"] truthy,
    }
    Runtime {
        api_mode_is_codex_app_server ["api_mode"] eq => "codex_app_server",
    }
}
