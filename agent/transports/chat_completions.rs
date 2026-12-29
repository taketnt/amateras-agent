use super::codex::{bounded_prompt_cache_key, cache_scope_from_session_id, content_cache_key};
use super::{
    base::ProviderTransport,
    types::{NormalizedResponse, ToolCall, Usage},
};
use crate::session_rules::turns::{
    coalesce_tool_call_id, tool_call_id_variants, tool_result_id_variants,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
pub struct ChatCompletionsTransport;
const TIMEOUT: &str = "Connect timeout, please try again later.";
pub fn router_timeout_shim_may_follow(text: &str) -> bool {
    TIMEOUT.starts_with(text.trim_start())
}
pub fn is_router_timeout_shim(r: &Value) -> bool {
    let msg = &r["choices"][0]["message"];
    r["choices"].as_array().is_some_and(|a| a.len() == 1)
        && msg["content"].as_str().map(str::trim) == Some(TIMEOUT)
        && msg["tool_calls"].as_array().is_none_or(Vec::is_empty)
        && r["usage"]["completion_tokens"].as_u64().unwrap_or(0) == 0
}
fn mistral_id(key: &str) -> String {
    if key.len() == 9 && key.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return key.into();
    }
    let mut n = Sha256::digest(key.as_bytes())[..8]
        .iter()
        .fold(0u64, |v, b| (v << 8) | u64::from(*b));
    (0..9)
        .map(|_| {
            let i = (n % 62) as usize;
            n /= 62;
            b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz"[i] as char
        })
        .collect()
}
fn cache_counts(u: &Value) -> (u64, u64) {
    let d = &u["prompt_tokens_details"];
    let cached = d["cached_tokens"]
        .as_u64()
        .filter(|n| *n > 0)
        .or_else(|| u["prompt_cache_hit_tokens"].as_u64())
        .unwrap_or(0);
    (cached, d["cache_write_tokens"].as_u64().unwrap_or(0))
}
impl ChatCompletionsTransport {
    pub fn extract_cache_stats(&self, r: &Value) -> Option<Value> {
        let (c, w) = cache_counts(&r["usage"]);
        (c > 0 || w > 0).then(|| json!({"cached_tokens":c,"creation_tokens":w}))
    }
}
impl ProviderTransport for ChatCompletionsTransport {
    fn extract_cache_stats(&self, response: &Value) -> Option<Value> {
        ChatCompletionsTransport::extract_cache_stats(self, response)
    }

    fn api_mode(&self) -> &str {
        "chat_completions"
    }
    fn convert_messages(&self, messages: &[Value], p: &Value) -> Result<Value, String> {
        let mut out = vec![];
        let mut ids = HashMap::<&str, HashSet<String>>::new();
        let mistral = p["mistral_tool_ids"] == true || p["provider"] == "mistral";
        for m in messages {
            let role = m["role"].as_str().ok_or("missing message role")?;
            if !matches!(
                role,
                "assistant" | "tool" | "user" | "system" | "developer" | "function"
            ) {
                return Err("unsupported chat role".into());
            }
            let wire = if role == "developer" && p["system_role"] == "system" {
                "system"
            } else {
                role
            };
            let mut row = json!({"role":wire,"content":m["content"]});
            if role != "tool" && m["name"].is_string() {
                row["name"] = m["name"].clone();
            }
            if role == "assistant" {
                ids.clear();
                if p["replay_reasoning"] == true {
                    for k in ["reasoning_content", "reasoning", "reasoning_details"] {
                        if !m[k].is_null() {
                            row[k] = m[k].clone();
                        }
                    }
                    if let Some(a) = row["reasoning_details"].as_array_mut() {
                        a.retain(|x| {
                            !x["type"].as_str().is_some_and(|t| {
                                t.ends_with(".native_assistant")
                                    && p["native_reasoning_details_type"] != t
                            })
                        });
                    }
                }
                let mut calls = vec![];
                for tc in m["tool_calls"].as_array().into_iter().flatten() {
                    let key = coalesce_tool_call_id(tc);
                    if key.is_empty() {
                        return Err("missing call ID".into());
                    }
                    let id = if mistral {
                        mistral_id(key)
                    } else {
                        tc["id"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .unwrap_or(key)
                            .into()
                    };
                    for variant in tool_call_id_variants(tc) {
                        ids.entry(variant).or_default().insert(id.clone());
                    }
                    let f = &tc["function"];
                    let name = f["name"].as_str().ok_or("missing function name")?;
                    let args = f["arguments"]
                        .as_str()
                        .map(str::to_string)
                        .unwrap_or_else(|| {
                            if f["arguments"].is_null() {
                                "{}".into()
                            } else {
                                f["arguments"].to_string()
                            }
                        });
                    let mut call = json!({"id":id,"type":"function","function":{"name":name,"arguments":args}});
                    if p["replay_signatures"] == true {
                        if let Some(sig) =
                            tc["extra_content"]["google"]["thought_signature"].as_str()
                        {
                            call["extra_content"] = json!({"google":{"thought_signature":sig}});
                        }
                    }
                    calls.push(call);
                }
                if !calls.is_empty() {
                    row["tool_calls"] = Value::Array(calls);
                }
            } else if role == "tool" {
                let key = m["tool_call_id"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .ok_or("missing result ID")?;
                let choices: HashSet<&String> = tool_result_id_variants(&m["tool_call_id"])
                    .into_iter()
                    .filter_map(|k| ids.get(k))
                    .flatten()
                    .collect();
                if choices.len() > 1 {
                    return Err("ambiguous result ID".into());
                }
                row["tool_call_id"] = json!(choices
                    .into_iter()
                    .next()
                    .cloned()
                    .unwrap_or_else(|| if mistral { mistral_id(key) } else { key.into() }));
            }
            out.push(row);
        }
        Ok(Value::Array(out))
    }
    fn convert_tools(&self, tools: &[Value]) -> Result<Value, String> {
        if tools.iter().any(|t| !t["function"]["name"].is_string()) {
            return Err("only named function tools are supported".into());
        }
        Ok(Value::Array(tools.to_vec()))
    }
    fn build_kwargs(
        &self,
        model: &str,
        messages: &[Value],
        tools: Option<&[Value]>,
        p: &Value,
    ) -> Result<Value, String> {
        let mut out = json!({"model":model,"messages":self.convert_messages(messages,p)?});
        if let Some(t) = tools.filter(|a| !a.is_empty()) {
            out["tools"] = self.convert_tools(t)?;
        }
        for source in [p, &p["request_overrides"]] {
            for k in [
                "temperature",
                "top_p",
                "max_tokens",
                "max_completion_tokens",
                "timeout",
                "tool_choice",
                "parallel_tool_calls",
                "reasoning_effort",
                "response_format",
                "stop",
                "seed",
                "prompt_cache_retention",
            ] {
                if !source[k].is_null() {
                    out[k] = source[k].clone();
                }
            }
        }
        if !out["max_completion_tokens"].is_null() || p["use_max_completion_tokens"] == true {
            if let Some(v) = out.as_object_mut().and_then(|m| m.remove("max_tokens")) {
                if out["max_completion_tokens"].is_null() {
                    out["max_completion_tokens"] = v;
                }
            }
        }
        let supplied = p["request_overrides"]["prompt_cache_key"]
            .as_str()
            .or_else(|| p["prompt_cache_key"].as_str());
        if let Some(key) = supplied.and_then(bounded_prompt_cache_key) {
            out["prompt_cache_key"] = json!(key);
        } else if p["supports_prompt_cache_key"] == true {
            let scope = p["cache_scope_id"]
                .as_str()
                .or_else(|| p["session_id"].as_str())
                .unwrap_or("");
            let instructions = messages
                .iter()
                .take_while(|m| matches!(m["role"].as_str(), Some("system" | "developer")))
                .filter_map(|m| m["content"].as_str())
                .collect::<Vec<_>>()
                .join("\n");
            if let Some(k) = content_cache_key(
                &instructions,
                tools.unwrap_or(&[]),
                cache_scope_from_session_id(scope),
            ) {
                out["prompt_cache_key"] = json!(k);
            }
        }
        if let Some(map) = out.as_object_mut() {
            for k in p["unsupported_params"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                if !matches!(k, "model" | "messages") {
                    map.remove(k);
                }
            }
        }
        Ok(out)
    }
    fn validate_response(&self, r: &Value) -> bool {
        r["choices"][0]["message"].is_object() && !is_router_timeout_shim(r)
    }
    fn normalize_response(&self, r: &Value) -> Result<NormalizedResponse, String> {
        if !self.validate_response(r) {
            return Err("invalid chat completion".into());
        }
        let ch = &r["choices"][0];
        let m = &ch["message"];
        let mut calls = vec![];
        for tc in m["tool_calls"].as_array().into_iter().flatten() {
            let f = &tc["function"];
            let Some(name) = f["name"].as_str().filter(|s| !s.is_empty()) else {
                continue;
            };
            let arguments = match &f["arguments"] {
                Value::String(s) => s.clone(),
                Value::Null => "{}".into(),
                v => v.to_string(),
            };
            let mut data = json!({});
            if !tc["extra_content"].is_null() {
                data["extra_content"] = tc["extra_content"].clone();
            }
            for k in ["thought_signature", "args_repaired"] {
                if !f[k].is_null() {
                    data[k] = f[k].clone();
                }
            }
            calls.push(ToolCall {
                id: tc["id"].as_str().map(str::to_string),
                name: name.into(),
                arguments,
                provider_data: data,
            });
        }
        let mut finish = match ch["finish_reason"].as_str().unwrap_or("stop") {
            "function_call" | "tool_use" => "tool_calls",
            "max_tokens" => "length",
            "end_turn" | "" => "stop",
            v => v,
        };
        let mut content = m["content"].as_str().map(str::to_string);
        let mut data = json!({});
        for k in [
            "refusal",
            "reasoning_content",
            "reasoning_details",
            "extra_content",
            "thinking",
        ] {
            if !m[k].is_null() {
                data[k] = m[k].clone();
            }
        }
        if let Some(s) = m["refusal"].as_str().filter(|s| {
            !s.trim().is_empty()
                && calls.is_empty()
                && content.as_deref().is_none_or(|v| v.trim().is_empty())
        }) {
            content = Some(s.into());
            if finish == "stop" {
                finish = "content_filter";
            }
        }
        let usage = r["usage"].is_object().then(|| {
            let u = &r["usage"];
            let prompt = u["prompt_tokens"].as_u64().unwrap_or(0);
            let completion = u["completion_tokens"].as_u64().unwrap_or(0);
            Usage {
                prompt_tokens: prompt,
                completion_tokens: completion,
                cached_tokens: cache_counts(u).0,
                total_tokens: u["total_tokens"]
                    .as_u64()
                    .unwrap_or(prompt.saturating_add(completion)),
            }
        });
        Ok(NormalizedResponse {
            content,
            tool_calls: (!calls.is_empty()).then_some(calls),
            finish_reason: finish.into(),
            usage,
            reasoning: ["reasoning", "reasoning_content", "thinking"]
                .iter()
                .find_map(|k| m[*k].as_str().filter(|s| !s.is_empty()))
                .map(str::to_string),
            provider_data: data,
            reasoning_promotion_veto: m["extra_content"]["google"]["thought"] == true,
        })
    }
}
