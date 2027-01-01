//! Explicit manual compression preparation. Preview never calls the summary provider.
use super::session_policy::{decode, PolicyResult};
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
        let mut words = vec![];
        for word in focus.split_whitespace() {
            match word.to_ascii_lowercase().as_str() {
                "--preview" | "--dry-run" | "--dryrun" => r.preview = true,
                "--aggressive" => return Err("unsupported_compress_options"),
                _ => words.push(word),
            }
        }
        let cleaned = words.join(" ");
        let lower = cleaned.to_ascii_lowercase();
        let mut tokens = lower
            .strip_prefix("up to ")
            .filter(|s| s.starts_with("here"))
            .unwrap_or(&lower)
            .split_whitespace();
        let first = tokens.next().unwrap_or("");
        let second = tokens.next();
        if first == "here"
            || (matches!(first, "-k" | "--keep") && second.is_some())
            || first.starts_with("--keep=")
        {
            r.partial = true;
            r.keep_last = first
                .strip_prefix("--keep=")
                .or(second)
                .and_then(|s| s.parse::<i64>().ok())
                .unwrap_or(2)
                .clamp(1, 100) as usize;
        } else if !cleaned.is_empty() {
            r.focus_topic = Some(cleaned);
        }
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
    let mut boundary = 0;
    if r.partial {
        let mut seen = 0;
        for (i, m) in messages.iter().enumerate().rev() {
            if m["role"] == "user" {
                boundary = i;
                seen += 1;
                if seen >= r.keep_last {
                    break;
                }
            }
        }
    }
    messages.split_at(if boundary > 0 {
        boundary
    } else {
        messages.len()
    })
}
pub fn compress_preview_fields(messages: &[Value], r: &CompressRequest, tokens: usize) -> Value {
    let (head, tail) = split_history(messages, r);
    let mut lines = vec![
        "Preview — no changes made.".to_string(),
        format!(
            "Would compress {} of {} message(s) (~{tokens} tokens currently in context).",
            head.len(),
            messages.len()
        ),
    ];
    if !tail.is_empty() {
        lines.push(format!(
            "Keeping the last {} exchange(s) ({} messages) verbatim.",
            r.keep_last,
            tail.len()
        ));
    } else if r.partial {
        lines.push("The split keeps everything. Full compression would be used.".into());
    }
    if let Some(topic) = &r.focus_topic {
        lines.push(format!("Focus topic: \"{topic}\""));
    }
    lines.push("Run the command again without --preview to apply.".into());
    json!({"status":"preview","lines":lines,"head_count":head.len(),"tail_count":tail.len(),"message_count":messages.len()})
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
    let mut skip = 0;
    if let (Some(last), Some(first)) = (compressed.last_mut(), tail.first()) {
        if last["role"] == first["role"]
            && matches!(first["role"].as_str(), Some("user" | "assistant"))
        {
            if let (Some(a), Some(b)) = (last["content"].as_str(), first["content"].as_str()) {
                let merged = format!("{a}\n\n{b}");
                if last["_data_use"] == first["_data_use"] && last["data_use"] == first["data_use"]
                {
                    last["content"] = json!(merged);
                    skip = 1;
                }
            }
            if skip == 0 {
                let role = if first["role"] == "user" {
                    "assistant"
                } else {
                    "user"
                };
                compressed.push(json!({"role":role,"content":""}));
            }
        }
    }
    compressed.extend_from_slice(&tail[skip..]);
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
