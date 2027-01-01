use super::{
    base::ProviderTransport,
    types::{NormalizedResponse, ToolCall, Usage},
};
use crate::session_rules::turns::coalesce_tool_call_id;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
pub struct CodexTransport;

pub fn cache_scope_from_session_id(s: &str) -> &str {
    if let Some((prefix, time)) = s.rsplit_once('_') {
        if let Some((job, date)) = prefix.rsplit_once('_') {
            if job.starts_with("cron_")
                && job.len() > 5
                && time.len() == 6
                && date.len() == 8
                && time.bytes().chain(date.bytes()).all(|b| b.is_ascii_digit())
            {
                return job;
            }
        }
    }
    s
}
fn cache_digest(input: &str) -> String {
    let hex = format!("{:x}", Sha256::digest(input.as_bytes()));
    format!("pck_{}", &hex[..24])
}
pub fn bounded_prompt_cache_key(raw: &str) -> Option<String> {
    let k = raw.trim();
    (!k.is_empty()).then(|| {
        if k.chars().count() > 64 {
            cache_digest(k)
        } else {
            k.to_string()
        }
    })
}
pub fn content_cache_key(instructions: &str, tools: &[Value], scope: &str) -> Option<String> {
    if instructions.is_empty() && tools.is_empty() {
        return None;
    }
    let mut sorted = tools.to_vec();
    sorted.sort_by_key(|t| {
        t["name"]
            .as_str()
            .or_else(|| t["type"].as_str())
            .unwrap_or("")
            .to_string()
    });
    let body = if sorted.is_empty() {
        String::new()
    } else {
        Value::Array(sorted).to_string()
    };
    Some(cache_digest(&format!("{scope}\0{instructions}\0{body}")))
}
fn content_parts(v: &Value, assistant: bool) -> Result<Vec<Value>, String> {
    let kind = if assistant {
        "output_text"
    } else {
        "input_text"
    };
    if let Some(text) = v.as_str() {
        return Ok(if text.is_empty() {
            vec![]
        } else {
            vec![json!({"type":kind,"text":text})]
        });
    }
    let mut out = vec![];
    if !v.is_null() && !v.is_array() {
        return Err("unsupported message content".into());
    }
    for part in v.as_array().into_iter().flatten() {
        match part["type"].as_str() {
            Some("text" | "input_text" | "output_text") => {
                out.push(json!({"type":kind,"text":part["text"].as_str().ok_or("invalid text")?}))
            }
            Some("image_url" | "input_image") if !assistant => {
                let img = &part["image_url"];
                let url = img
                    .as_str()
                    .or_else(|| img["url"].as_str())
                    .ok_or("invalid image URL")?;
                let detail = img["detail"]
                    .as_str()
                    .or_else(|| part["detail"].as_str())
                    .unwrap_or("auto");
                out.push(json!({"type":"input_image","image_url":url,"detail":detail}));
            }
            Some("refusal") if assistant => {
                out.push(json!({"type":"refusal","refusal":part["refusal"]}))
            }
            _ => return Err("unsupported Responses input block".into()),
        }
    }
    Ok(out)
}
fn arguments(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "{}".into(),
        v => v.to_string(),
    }
}
impl ProviderTransport for CodexTransport {
    fn api_mode(&self) -> &str {
        "codex_responses"
    }
    fn convert_messages(&self, messages: &[Value], p: &Value) -> Result<Value, String> {
        let mut out = Vec::new();
        let mut pending = HashSet::new();
        for m in messages {
            let role = m["role"].as_str().ok_or("missing message role")?;
            if role == "tool" {
                let id = m["tool_call_id"]
                    .as_str()
                    .unwrap_or("")
                    .split('|')
                    .next()
                    .unwrap_or("")
                    .trim();
                if id.is_empty() || !pending.remove(id) {
                    return Err("unpaired Responses tool result".into());
                }
                let output = if m["content"].is_array() {
                    Value::Array(content_parts(&m["content"], false)?)
                } else {
                    json!(arguments(&m["content"]))
                };
                out.push(json!({"type":"function_call_output","call_id":id,"output":output}));
                continue;
            }
            if !matches!(role, "user" | "assistant" | "developer" | "system") {
                return Err("unsupported Responses role".into());
            }
            let assistant = role == "assistant";
            if assistant && p["replay_encrypted_reasoning"] == true {
                for item in m["codex_reasoning_items"].as_array().into_iter().flatten() {
                    if item["type"] != "reasoning"
                        || !item["encrypted_content"].is_string()
                        || !p["issuer_kind"].is_string()
                        || !p["model"].is_string()
                        || item["_issuer_kind"] != p["issuer_kind"]
                        || item["_issuer_model"] != p["model"]
                    {
                        continue;
                    }
                    let mut replay = json!({"type":"reasoning","encrypted_content":item["encrypted_content"],"summary":item["summary"].as_array().cloned().unwrap_or_default()});
                    if p["replay_item_ids"] == true && item["id"].is_string() {
                        replay["id"] = item["id"].clone();
                    }
                    out.push(replay);
                }
            }
            let parts = content_parts(&m["content"], assistant)?;
            if !parts.is_empty() {
                let mut row = json!({"type":"message","role":role,"content":parts});
                if assistant {
                    row["status"] = json!(match m["status"].as_str() {
                        Some("incomplete") => "incomplete",
                        Some("in_progress") => "in_progress",
                        _ => "completed",
                    });
                    if matches!(m["phase"].as_str(), Some("commentary" | "final_answer")) {
                        row["phase"] = m["phase"].clone();
                    }
                }
                out.push(row);
            }
            if assistant {
                for call in m["tool_calls"].as_array().into_iter().flatten() {
                    let id = coalesce_tool_call_id(call);
                    if id.is_empty() || !pending.insert(id.to_string()) {
                        return Err("missing or duplicate Responses call ID".into());
                    }
                    let f = &call["function"];
                    let name = f["name"]
                        .as_str()
                        .filter(|s| !s.trim().is_empty())
                        .ok_or("missing tool name")?;
                    let mut row = json!({"type":"function_call","call_id":id,"name":name,"arguments":arguments(&f["arguments"])});
                    if p["replay_item_ids"] == true && call["response_item_id"].is_string() {
                        row["id"] = call["response_item_id"].clone();
                    }
                    out.push(row);
                }
            }
        }
        if !pending.is_empty() {
            return Err("missing Responses tool result".into());
        }
        Ok(Value::Array(out))
    }
    fn convert_tools(&self, tools: &[Value]) -> Result<Value, String> {
        let mut converted = vec![];
        let mut names = HashSet::new();
        for t in tools {
            let f = &t["function"];
            let name = f["name"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .ok_or("missing function name")?;
            if !names.insert(name) {
                return Err("duplicate Responses function name".into());
            }
            let parameters = f
                .get("parameters")
                .cloned()
                .unwrap_or_else(|| json!({"type":"object","properties":{}}));
            converted.push(json!({"type":"function","name":name,"parameters":parameters,
                "description":f["description"].as_str().unwrap_or(""),"strict":f["strict"].as_bool().unwrap_or(false)}));
        }
        Ok(Value::Array(converted))
    }
    fn build_kwargs(
        &self,
        model: &str,
        messages: &[Value],
        tools: Option<&[Value]>,
        p: &Value,
    ) -> Result<Value, String> {
        let mut instructions = p["instructions"].as_str().unwrap_or("").trim();
        let mut body = messages;
        if instructions.is_empty() {
            if let Some(m) = messages
                .first()
                .filter(|m| m["role"] == "system" && m["content"].is_string())
            {
                instructions = m["content"].as_str().unwrap_or("").trim();
                body = &messages[1..];
            }
        }
        if instructions.is_empty() {
            instructions = "You are Amateras Agent.";
        }
        let options = json!({"replay_item_ids":p["replay_item_ids"],"replay_encrypted_reasoning":p["replay_encrypted_reasoning"],"issuer_kind":p["issuer_kind"],"model":model});
        let mut out = json!({"model":model,"store":false,"instructions":instructions,"input":self.convert_messages(body,&options)?});
        if let Some(t) = tools.filter(|x| !x.is_empty()) {
            out["tools"] = self.convert_tools(t)?;
            out["tool_choice"] = json!("auto");
            out["parallel_tool_calls"] = json!(true);
        }
        if p["supports_prompt_cache_key"] != false {
            let logical_scope =
                crate::agent::chat_completion_helpers::prompt_cache_scope_for_agent(p)
                    .unwrap_or_default();
            let scope = cache_scope_from_session_id(&logical_scope);
            let key = p["request_overrides"]["prompt_cache_key"]
                .as_str()
                .and_then(bounded_prompt_cache_key)
                .or_else(|| {
                    content_cache_key(
                        instructions,
                        out["tools"].as_array().map(Vec::as_slice).unwrap_or(&[]),
                        scope,
                    )
                });
            if let Some(k) = key {
                out["prompt_cache_key"] = json!(k);
            }
        }
        if p["is_codex_backend"] != true {
            if let Some(max) = p["max_tokens"].as_u64().filter(|n| *n > 0) {
                out["max_output_tokens"] = json!(max);
            }
        }
        if let Some(t) = p["timeout"].as_f64().filter(|n| *n > 0.0) {
            out["timeout"] = json!(t);
        }
        let verbosity = p
            .get("text_verbosity")
            .unwrap_or(&p["config"]["agent"]["text_verbosity"])
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        if let Some(v @ ("low" | "medium" | "high")) =
            (p["provider"] != "xai" && p["is_xai_responses"] != true).then_some(verbosity.as_str())
        {
            out["text"] = json!({"verbosity":v});
        }
        let resolved = crate::amateras_constants::resolve_reasoning_config(&p["config"], model);
        let reasoning = p
            .get("reasoning_config")
            .filter(|v| v.is_object())
            .or(resolved.as_ref())
            .unwrap_or(&Value::Null);
        if p["supports_reasoning"] == true && reasoning["enabled"] != false {
            if let Some(e @ ("none" | "minimal" | "low" | "medium" | "high" | "xhigh")) =
                reasoning["effort"].as_str()
            {
                out["reasoning"] = json!({"effort":e});
                if p["replay_encrypted_reasoning"] == true {
                    out["include"] = json!(["reasoning.encrypted_content"]);
                }
            }
        }
        if let Some(v @ ("24h" | "in_memory")) = p["prompt_cache_retention"].as_str() {
            out["prompt_cache_retention"] = json!(v);
        }
        Ok(out)
    }
    fn validate_response(&self, r: &Value) -> bool {
        crate::agent::turn_response_check::reasoning_deadline_exceeded(r)
            || r["output"].as_array().is_some_and(|a| !a.is_empty())
            || (r["status"] == "incomplete"
                && matches!(
                    r["incomplete_details"]["reason"].as_str(),
                    Some("content_filter" | "reasoning_deadline_exceeded")
                ))
    }
    fn normalize_response(&self, r: &Value) -> Result<NormalizedResponse, String> {
        let fallback = r["output_text"].as_str().filter(|s| !s.trim().is_empty());
        if !self.validate_response(r) && fallback.is_none() {
            return Err("invalid Responses result".into());
        }
        let mut texts = vec![];
        let mut commentary = vec![];
        let mut reasons = vec![];
        let mut calls = vec![];
        let mut reasoning_items = vec![];
        let mut message_items = vec![];
        let expired = crate::agent::turn_response_check::reasoning_deadline_exceeded(r);
        let mut refusal = false;
        for (i, item) in r["output"].as_array().into_iter().flatten().enumerate() {
            match item["type"].as_str() {
                Some("function_call") if expired => continue,
                Some("function_call") => {
                    let name = item["name"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .ok_or("missing Responses tool name")?;
                    let call = item["call_id"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .ok_or("missing Responses call ID")?;
                    let id = item["id"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .map_or_else(|| call.to_string(), |v| format!("{call}|{v}"));
                    calls.push(ToolCall{id:Some(id),name:name.into(),arguments:arguments(&item["arguments"]),
                        provider_data:json!({"call_id":call,"response_item_id":item["id"],"_codex_output_index":i})});
                }
                Some("message") => {
                    for part in item["content"].as_array().into_iter().flatten() {
                        if let Some(s) = part["refusal"].as_str() {
                            refusal = true;
                            texts.push(s);
                        } else if let Some(s) = part["text"].as_str() {
                            if item["phase"] == "commentary" {
                                commentary.push(s);
                            } else {
                                texts.push(s);
                            }
                        }
                    }
                    message_items.push(json!({"type":"message","id":item["id"],"phase":item["phase"],"content":item["content"],"status":item["status"],"_codex_output_index":i}));
                }
                Some("reasoning") => {
                    for s in item["summary"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|p| p["text"].as_str())
                    {
                        reasons.push(s);
                    }
                    reasoning_items.push(json!({"type":"reasoning","id":item["id"],"summary":item["summary"],"encrypted_content":item["encrypted_content"],"_codex_output_index":i}));
                }
                Some("output_text") => {
                    if let Some(s) = item["text"].as_str() {
                        texts.push(s);
                    }
                }
                _ => {}
            }
        }
        if texts.is_empty() && commentary.is_empty() {
            texts.extend(fallback);
        }
        let mut data = json!({});
        if !reasoning_items.is_empty() {
            data["codex_reasoning_items"] = Value::Array(reasoning_items);
        }
        if !message_items.is_empty() {
            data["codex_message_items"] = Value::Array(message_items);
        }
        if !commentary.is_empty() {
            data["commentary"] = json!(commentary);
        }
        let finish = if refusal || r["incomplete_details"]["reason"] == "content_filter" {
            "content_filter"
        } else if expired {
            crate::agent::turn_response_check::REASONING_DEADLINE_EXCEEDED
        } else if r["status"] == "incomplete" {
            "length"
        } else if !calls.is_empty() {
            "tool_calls"
        } else {
            "stop"
        };
        let usage = r["usage"].is_object().then(|| {
            let u = &r["usage"];
            let prompt = u["input_tokens"].as_u64().unwrap_or(0);
            let completion = u["output_tokens"].as_u64().unwrap_or(0);
            Usage {
                prompt_tokens: prompt,
                completion_tokens: completion,
                cached_tokens: u["input_tokens_details"]["cached_tokens"]
                    .as_u64()
                    .unwrap_or(0),
                total_tokens: u["total_tokens"]
                    .as_u64()
                    .unwrap_or(prompt.saturating_add(completion)),
            }
        });
        Ok(NormalizedResponse {
            content: (!texts.is_empty()).then(|| texts.join("\n")),
            tool_calls: (!calls.is_empty()).then_some(calls),
            reasoning: (!reasons.is_empty()).then(|| reasons.join("\n\n")),
            usage,
            finish_reason: finish.into(),
            provider_data: data,
            reasoning_promotion_veto: true,
        })
    }
}

crate::hermes_cli::config::readers! {
    ReasoningConfig {
        enabled,
        effort,
    }
}

pub fn matches_openai_responses_hosts(value: &str) -> bool {
    matches!(value, "api.openai.com" | "chatgpt.com")
}

pub fn matches_public_openai_responses_hosts(value: &str) -> bool {
    matches!(
        value,
        "api.openai.com" | "us.api.openai.com" | "eu.api.openai.com"
    )
}

pub const ORDERED_EXTENDED_PROMPT_CACHE_MODELS: &[&str] = &[
    "gpt-5.5-pro",
    "gpt-5.5",
    "gpt-5.4",
    "gpt-5.2",
    "gpt-5.1-codex-max",
    "gpt-5.1-codex-mini",
    "gpt-5.1-chat-latest",
    "gpt-5.1-codex",
    "gpt-5.1",
    "gpt-5-codex",
    "gpt-5",
    "gpt-4.1",
];

crate::native::patterns::compiled!(CRON_SESSION_ID_PATTERN, r#"^(cron_.+)_\d{8}_\d{6}$"#);

crate::native::inputs::fields! {
    Kwargs {
        base_url,
        client_video_read,
        context_management,
        endpoint,
        include,
        is_xai_responses,
        issuer_kind,
        issuer_model,
        model,
        reasoning,
        replay_encrypted_reasoning => true,
        service_tier,
        tools,
    }
    Msg {
        codex_reasoning_items,
        role,
        tool_call_id,
        tool_calls || [],
    }
    Params {
        cache_scope_id,
        context_management,
        instructions => "",
        is_codex_backend,
        max_tokens,
        profile_reasoning,
        reasoning_config,
        replay_encrypted_reasoning => true,
        request_overrides || {},
        session_id,
        text_verbosity,
        timeout,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Call {
        call_id,
        id,
    }
    Details {
        reason,
    }
    Item {
        content,
        type_field ["type"] || "",
    }
}

crate::native::inputs::required! {
    Container {
        prompt_cache_key,
    }
    Experimental {
        persistent,
    }
    Kwargs {
        extra_body,
        input,
        reasoning,
    }
    Params {
        max_tokens,
        profile_reasoning,
    }
    Reasoning {
        experimental,
    }
    ReasoningConfig {
        effort,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Container {
        prompt_cache_key ["prompt_cache_key"],
    }
    RequestOverrides {
        instructions ["instructions"],
    }
    Text {
        all_turns ["all_turns"],
        reasoning_context ["reasoning.context"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Experimental {
        persistent,
    }
    ExtraBody {
        provider || {},
    }
    Normalized {
        extra_body,
    }
    Persistent {
        deadline || "",
    }
    Reasoning {
        effort || "",
        experimental,
    }
    ReasoningConfig {
        enabled,
    }
}

crate::native::inputs::edits! {
    Container {
        pop_prompt_cache_key remove ["prompt_cache_key"] => null,
    }
    Experimental {
        pop_persistent remove ["persistent"] => null,
    }
    Kwargs {
        pop_prompt_cache_options remove ["prompt_cache_options"] => null,
        pop_service_tier remove ["service_tier"] => null,
        pop_timeout remove ["timeout"] => null,
        setdefault_parallel_tool_calls insert ["parallel_tool_calls"] => true,
        setdefault_tool_choice insert ["tool_choice"] => "auto",
    }
    Msg {
        pop_codex_reasoning_items remove ["codex_reasoning_items"],
    }
    Reasoning {
        pop_context remove ["context"] => null,
        pop_effort remove ["effort"] => null,
        pop_experimental remove ["experimental"] => null,
    }
}

crate::native::inputs::assign! {
    Container {
        set_prompt_cache_key ["prompt_cache_key"],
    }
    Experimental {
        set_persistent ["persistent"],
    }
    ExtraBody {
        set_provider ["provider"],
    }
    Fields {
        set_include ["include"],
        set_reasoning ["reasoning"],
    }
    Kwargs {
        set_context_management ["context_management"],
        set_extra_body ["extra_body"],
        set_include ["include"],
        set_max_output_tokens ["max_output_tokens"],
        set_model ["model"],
        set_parallel_tool_calls ["parallel_tool_calls"] => true,
        set_prompt_cache_key ["prompt_cache_key"],
        set_reasoning ["reasoning"],
        set_text ["text"],
        set_timeout ["timeout"],
        set_tool_choice ["tool_choice"] => "auto",
        set_tools ["tools"],
    }
    Msg {
        set_codex_reasoning_items ["codex_reasoning_items"],
    }
    Persistent {
        set_deadline ["deadline"],
    }
    Reasoning {
        set_effort ["effort"],
        set_experimental ["experimental"],
    }
}

crate::native::inputs::checks! {
    Kwargs {
        client_video_read_is_true ["client_video_read"] eq => true,
        is_xai_responses_is_true ["is_xai_responses"] eq => true,
        service_tier_is_priority ["service_tier"] eq => "priority",
    }
    Params {
        is_codex_backend_is_not_true ["is_codex_backend"] ne => true,
        is_codex_backend_is_true ["is_codex_backend"] eq => true,
        is_xai_responses_is_true ["is_xai_responses"] eq => true,
        max_tokens_is_not_null ["max_tokens"] ne => null,
        profile_reasoning_is_not_null ["profile_reasoning"] ne => null,
    }
    ReasoningConfig {
        enabled_is_false ["enabled"] eq => false,
        has_effort ["effort"] truthy,
    }
}

crate::native::inputs::normalized! {
    Params {
        base_url_strip ["base_url"] trim true true => "",
        provider_strip_lower ["provider"] trim_lower true true => "",
    }
    Persistent {
        deadline_strip ["deadline"] trim true true => "",
    }
    Reasoning {
        effort_strip_lower ["effort"] trim_lower true true => "",
    }
    ReasoningConfig {
        effort_strip_lower ["effort"] trim_lower true true => "",
    }
}
