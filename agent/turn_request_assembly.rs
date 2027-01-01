use super::{
    message_metadata, message_sanitization, model_metadata, request_tool_rows,
    tool_history_as_text::tool_history_for_request,
};
use serde_json::{json, Value};

#[derive(Debug, Clone)]
pub struct AssembledRequest {
    pub api_messages: Vec<Value>,
    pub tools_for_api: Vec<Value>,
    pub approx_tokens: usize,
    pub request_pressure_tokens: usize,
    pub total_chars: usize,
    /// Local diagnostics only. Not part of the model request.
    pub empty_messages_repaired: usize,
}

pub fn assemble_api_request(
    history: &[Value],
    tools: &[Value],
    options: &Value,
) -> AssembledRequest {
    assemble_with_media(history, tools, options, &mut Default::default())
}
/// Reuse one media policy per session when retired clips and screenshot
/// IDs must remain retired across independent requests.
pub fn assemble_with_media(
    history: &[Value],
    tools: &[Value],
    options: &Value,
    media: &mut super::audio_eviction_policy::OutboundMedia,
) -> AssembledRequest {
    let mut rows = history.to_vec();
    if let Some(system) = options["active_system_prompt"]
        .as_str()
        .filter(|s| !s.is_empty())
    {
        if rows.first().is_some_and(|m| m["role"] == "system") {
            rows[0]["content"] = json!(system);
        } else {
            rows.insert(0, json!({"role":"system","content":system}));
        }
    }
    if let Some(prefill) = options["prefill_messages"].as_array() {
        let at = usize::from(rows.first().is_some_and(|r| r["role"] == "system"));
        rows.splice(at..at, prefill.iter().cloned());
    }
    let (mut rows, empty_messages_repaired) =
        super::agent_runtime_helpers::sanitize_with_repair_count(rows);
    // Resolve repeated call IDs using their durable UIDs before removing
    // those local fields from the provider copy.
    for row in &mut rows {
        message_metadata::prepare_accounting_copy(row);
    }
    super::agent_runtime_helpers::sanitize_tool_call_arguments(&mut rows);
    super::conversation_loop::canonicalize_api_tool_calls(&mut rows);
    media.prepare(&mut rows, options);
    if !options.is_null() {
        let project = request_tool_rows::tool_call_projection(options);
        let mut clean: Vec<Value> = Vec::with_capacity(rows.len());
        for mut row in rows {
            project(&mut row);
            if let Some(Value::String(s)) = row.get_mut("content") {
                *s = s.trim().to_owned();
            }
            if row["role"] == "assistant"
                && row["content"].as_str().unwrap_or_default().is_empty()
                && !row["content"].is_array()
                && row["tool_calls"].as_array().is_none_or(|a| a.is_empty())
                && !row["reasoning_content"].is_null()
                && options["api_mode"] != "codex_responses"
            {
                continue;
            }
            if row["role"] == "user" {
                if let Some(prev) = clean.last_mut().filter(|p| p["role"] == "user") {
                    if let (Some(Value::String(first)), Some(next)) =
                        (prev.get_mut("content"), row["content"].as_str())
                    {
                        first.push_str("\n\n");
                        first.push_str(next);
                        continue;
                    }
                }
            }
            if let Some(map) = row.as_object_mut() {
                map.remove("_reasoning_tokens");
            }
            clean.push(row);
        }
        rows = clean;
        if options["strip_images"] == true {
            message_sanitization::strip_request_images(&mut rows, || {});
        }
    }
    if super::chat_completion_helpers::has_route(options) {
        rows = super::chat_completion_helpers::prepare_chat_history(&rows, options);
    } else if rows.iter().any(super::reasoning_carriers::has_record) {
        rows = super::reasoning_carriers::for_request(&rows, options);
    }
    if let Some(pad) = options["reasoning_pad"].as_bool() {
        message_sanitization::reapply_reasoning_echo(&mut rows, pad, None);
    }
    let suffix = options["retry_hint"].as_str().unwrap_or_default();
    if !suffix.is_empty() {
        if let Some(Value::String(s)) = rows.last_mut().and_then(|r| r.get_mut("content")) {
            s.push_str(suffix);
        } else {
            rows.push(json!({"role":"user","content":suffix}));
        }
    }
    let tools_for_api = if options["disable_tools"] == true {
        vec![]
    } else {
        tools.to_vec()
    };
    let api_messages =
        match tool_history_for_request(&rows, &tools_for_api, options["tool_choice"].as_str()) {
            std::borrow::Cow::Borrowed(_) => rows,
            std::borrow::Cow::Owned(projected) => projected,
        };
    let super::prompt_caching::PromptCachePlan {
        messages: mut api_messages,
        tools: tools_for_api,
    } = super::agent_runtime_helpers::plan_cache_sections_for_destination(
        api_messages,
        tools_for_api,
        options,
    );
    let approx_tokens = model_metadata::for_route(&api_messages, options);
    message_metadata::drop_request_reasoning_tokens(&mut api_messages);
    let request_pressure_tokens = options["anchored_context_tokens"]
        .as_u64()
        .map(|n| (n as usize).saturating_add(model_metadata::estimate_tokens_rough(suffix)))
        .unwrap_or_else(|| {
            approx_tokens.max(
                options["observed_input_tokens"]
                    .as_u64()
                    .unwrap_or_default() as usize,
            )
        });
    AssembledRequest {
        empty_messages_repaired,
        api_messages,
        tools_for_api,
        approx_tokens,
        request_pressure_tokens,
        total_chars: approx_tokens.saturating_mul(4),
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        role,
    }
}

crate::native::inputs::required! {
    Am {
        content,
    }
    Prepared {
        messages,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Am {
        content,
    }
}

crate::native::inputs::assign! {
    Am {
        set_content ["content"],
    }
    Row {
        set_delegated_brief ["_delegated_brief"] => true,
    }
}

crate::native::inputs::checks! {
    Row {
        role_is_user ["role"] eq => "user",
    }
}
