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
pub fn pareto_score(raw: &Value) -> Option<f64> {
    raw.as_f64()
        .or_else(|| raw.as_str()?.trim().parse().ok())
        .filter(|n| (0.0..=1.0).contains(n))
}
pub fn openrouter_body(model: &str, p: &Value) -> Value {
    let mut body = json!({});
    let route = if let Some(url) = p["base_url"].as_str().filter(|s| !s.is_empty()) {
        crate::agent::auxiliary_openai_url::parse_endpoint(url)
            .is_some_and(|e| e.host == "openrouter.ai")
    } else {
        p["provider"] == "openrouter" || p["is_openrouter"] == true
    };
    if !route || p["is_openrouter"] == false {
        return body;
    }
    let prefs = crate::agent::chat_completion_helpers::provider_preferences_for_agent(p, model);
    if prefs.as_object().is_some_and(|m| !m.is_empty()) {
        body["provider"] = prefs
    }
    if model == "openrouter/pareto-code" {
        if let Some(score) = pareto_score(
            p.get("openrouter_min_coding_score")
                .unwrap_or(&p["config"]["openrouter"]["min_coding_score"]),
        ) {
            body["plugins"] = json!([{"id":"pareto-router","min_coding_score":score}]);
        }
    }
    body
}
pub struct ChatCompletionsTransport;
const TIMEOUT: &str = "Connect timeout, please try again later.";
pub fn router_timeout_shim_may_follow(text: &str) -> bool {
    !text.is_empty() && TIMEOUT.starts_with(text.trim_start())
}
pub fn is_router_timeout_shim(r: &Value) -> bool {
    let msg = &r["choices"][0]["message"];
    r["choices"].as_array().is_some_and(|a| a.len() == 1)
        && msg["content"].as_str().map(str::trim) == Some(TIMEOUT)
        && msg["tool_calls"].as_array().is_none_or(Vec::is_empty)
        && r["usage"]["completion_tokens"].as_u64().unwrap_or(0) == 0
}
/// Both halves of a tool exchange must use the same nine-character ID,
/// including when a compatible proxy fronts a Mistral model.
pub fn route_requires_mistral_tool_ids(provider: &str, model: &str, base_url: &str) -> bool {
    let model = model.to_ascii_lowercase();
    provider.trim().eq_ignore_ascii_case("mistral")
        || crate::utils::urls::base_url_host_matches(base_url, "mistral.ai")
        || ORDERED_MISTRAL_MODEL_MARKERS
            .iter()
            .any(|marker| model.contains(marker))
}

fn mistral_id(key: &str) -> String {
    if MISTRAL_TOOL_ID_PATTERN.is_match(key) {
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
        let mistral = p["mistral_tool_ids"] == true
            || route_requires_mistral_tool_ids(
                p["provider"].as_str().unwrap_or_default(),
                p["model"].as_str().unwrap_or_default(),
                p["base_url"].as_str().unwrap_or_default(),
            );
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
        let extra = openrouter_body(model, p);
        if extra.as_object().is_some_and(|m| !m.is_empty()) {
            out["extra_body"] = extra
        }
        if out.get("reasoning_effort").is_none() {
            if let Some(e) = crate::agent::reasoning_params::effort_for_model(p, model) {
                out["reasoning_effort"] = e.into()
            }
        }
        add_prompt_cache_key(&mut out, p, p["supports_prompt_cache_key"] == true);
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
        use crate::agent::reasoning_carriers::{field, refusal_replacement};
        let replacement = refusal_replacement(m);
        let mut row = m.clone();
        row["role"] = "assistant".into();
        if let Some(refusal) = replacement {
            row["content"] = refusal.into();
            if finish == "stop" {
                finish = "content_filter";
            }
        } else {
            row = crate::agent::turn_response_intake::normalize_model_response(row);
        }
        let content = row["content"].as_str().map(str::to_string);
        let mut data = json!({});
        for k in [
            "refusal",
            "reasoning_content",
            "reasoning_details",
            "extra_content",
            "thinking",
        ] {
            let value = field(&row, k);
            if !value.is_null() {
                data[k] = value.clone();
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
                .find_map(|k| field(&row, k).as_str().filter(|s| !s.is_empty()))
                .map(str::to_string),
            provider_data: data,
            reasoning_promotion_veto: row["reasoning_promotion_veto"] == true
                || crate::agent::reasoning_carriers::is_google_thought_delta(m),
        })
    }
}

/// Only the first instruction is static. Later system/developer messages can
/// be injected by the conversation and must not churn the cache key.
pub fn static_prompt_instructions(messages: &[Value]) -> std::borrow::Cow<'_, str> {
    let Some(first) = messages
        .first()
        .filter(|row| matches!(row["role"].as_str(), Some("system" | "developer")))
    else {
        return "".into();
    };
    match &first["content"] {
        Value::String(text) => text.as_str().into(),
        blocks => blocks.to_string().into(),
    }
}

pub fn add_prompt_cache_key(request: &mut Value, options: &Value, supported: bool) {
    if let Some(raw) = options["request_overrides"]
        .get("prompt_cache_key")
        .or_else(|| options.get("prompt_cache_key"))
    {
        if let Some(key) = raw.as_str().and_then(bounded_prompt_cache_key) {
            request["prompt_cache_key"] = json!(key);
        }
        return;
    }
    if !supported {
        return;
    }
    let scope = crate::agent::chat_completion_helpers::prompt_cache_scope_for_agent(options)
        .unwrap_or_default();
    let messages = request["messages"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let tools = request["tools"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    if let Some(key) = content_cache_key(
        &static_prompt_instructions(messages),
        tools,
        cache_scope_from_session_id(&scope),
    ) {
        request["prompt_cache_key"] = json!(key);
    }
}

crate::hermes_cli::config::readers! {
    ReasoningConfig {
        enabled,
        effort => "medium",
    }
}

pub fn matches_gemini_signature_providers(value: &str) -> bool {
    matches!(value, "gemini" | "vertex")
}

pub const ORDERED_RESPONSES_TOOL_CALL_FIELDS: &[&str] =
    &["call_id", "response_item_id", "_codex_output_index"];

pub const ORDERED_MISTRAL_MODEL_MARKERS: &[&str] = &[
    "mistral",
    "magistral",
    "mixtral",
    "devstral",
    "codestral",
    "ministral",
    "pixtral",
    "voxtral",
];

pub const ORDERED_GEMINI_SIGNATURE_HOSTS: &[&str] = &[
    "generativelanguage.googleapis.com",
    "aiplatform.googleapis.com",
];

crate::native::patterns::compiled!(MISTRAL_TOOL_ID_PATTERN, r#"\A(?:^[A-Za-z0-9]{9}$)\z"#);

crate::native::inputs::fields! {
    ApiKwargs {
        extra_body,
        tools,
    }
    Kwargs {
        base_url,
        provider,
        provider_profile,
    }
    Msg {
        reasoning_details,
        role,
        tool_call_id,
        tool_calls,
    }
    OpenaiCompatExtra {
        google => {},
    }
    Params {
        cache_scope_id,
        data_use,
        endpoint_reasoning,
        ephemeral_max_output_tokens,
        extra_body_additions,
        is_kimi => false,
        is_openrouter => false,
        lmstudio_reasoning_options,
        max_tokens,
        max_tokens_param_fn,
        model_lower,
        ollama_num_ctx,
        openrouter_min_coding_score,
        profile_endpoint => false,
        provider_preferences,
        provider_profile,
        qwen_session_metadata,
        reasoning_config,
        request_compat,
        session_id,
        supports_reasoning => false,
        temperature,
        timeout,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Part {
        image_url,
        type_field ["type"],
    }
}

crate::native::inputs::required! {
    CTc {
        id,
    }
    Msg {
        reasoning_details,
        tool_call_id,
    }
    Params {
        endpoint_reasoning,
        extra_body_additions,
        provider_preferences,
        request_overrides,
        temperature,
        timeout,
    }
    Tc {
        extra_content,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    It {
        gemini ["gemini"],
    }
    Msg {
        name ["name"],
        tool_calls ["tool_calls"],
    }
    StripKeys {
        reasoning_details ["reasoning_details"],
    }
    Tc {
        extra_content ["extra_content"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Base {
        content,
    }
    CTc {
        id,
    }
    Cur {
        role,
        tool_call_id,
        tool_calls,
    }
    ExtraBody {
        extra_body => {},
    }
    ExtraContent {
        google,
    }
    First {
        content,
        role,
    }
    Image {
        url,
    }
    Orig {
        tool_call_id,
        tool_calls,
    }
    OTc {
        id,
    }
    Params {
        supports_prompt_cache_key => false,
    }
    ReasoningConfig {
        effort => "medium",
        enabled,
    }
    Tc {
        id,
    }
}

crate::native::inputs::edits! {
    OutMsg {
        pop_tool_calls remove ["tool_calls"] => null,
    }
}

crate::native::inputs::assign! {
    ApiKwargs {
        set_extra_body ["extra_body"],
        set_prompt_cache_key ["prompt_cache_key"],
        set_reasoning_effort ["reasoning_effort"],
        set_temperature ["temperature"],
        set_timeout ["timeout"],
        set_tools ["tools"],
    }
    ExtraBody {
        set_extra_body ["extra_body"],
        set_plugins ["plugins"],
        set_provider ["provider"],
        set_reasoning ["reasoning"],
        set_thinking ["thinking"],
        set_thinking_config ["thinking_config"],
    }
    OpenaiCompatExtra {
        set_google ["google"],
    }
    OutMsg {
        set_reasoning_details ["reasoning_details"],
        set_tool_call_id ["tool_call_id"],
        set_tool_calls ["tool_calls"],
    }
    Params {
        set_data_use ["data_use"],
    }
    ProviderData {
        set_reasoning_content ["reasoning_content"],
        set_reasoning_details ["reasoning_details"],
        set_refusal ["refusal"],
    }
}

crate::native::inputs::checks! {
    Msg {
        role_is_assistant ["role"] eq => "assistant",
        role_is_tool ["role"] eq => "tool",
    }
    Params {
        endpoint_reasoning_is_not_null ["endpoint_reasoning"] ne => null,
        has_extra_body_additions ["extra_body_additions"] truthy,
        has_request_overrides ["request_overrides"] truthy,
        temperature_is_not_null ["temperature"] ne => null,
        timeout_is_not_null ["timeout"] ne => null,
    }
    ReasoningConfig {
        enabled_is_false ["enabled"] eq => false,
    }
}

crate::native::inputs::normalized! {
    Kwargs {
        model_lower ["model"] lower true true => "",
    }
    Params {
        provider_name_strip_lower ["provider_name"] trim_lower true true => "",
    }
}

#[cfg(test)]
mod cache_scope_tests {
    use super::*;
    use crate::agent::{transports::codex::CodexTransport, turn_api_request::build_api_request};

    fn request(options: &Value) -> Value {
        let mut opts = options.clone();
        opts["supports_prompt_cache_key"] = json!(true);
        build_api_request(
            &[
                json!({"role":"system","content":"rules"}),
                json!({"role":"user","content":"hello"}),
            ],
            &[],
            &opts,
        )
        .unwrap()
    }
    fn key(options: &Value) -> Value {
        request(options)["prompt_cache_key"].clone()
    }

    #[test]
    fn physical_rotation_preserves_logical_scope() {
        let first = key(&json!({"session_id":"one"}));
        assert_eq!(first, "pck_d022fc35249f3153c43d73fd");
        let opts =
            json!({"session_id":"second","cache_scope":{"has_store":true,"lineage_root":"one"}});
        assert_eq!(first, key(&opts));
        assert_ne!(
            first,
            key(&json!({"session_id":"second","cache_scope":{"lineage_root":"one"}}))
        );
    }
    #[test]
    fn inherited_and_explicit_scope_precedence() {
        let mut opts = json!({"session_id":"physical","cache_scope":{"has_store":true,"lineage_root":"root","inherited_scope":"parent"}});
        assert_eq!(key(&opts), key(&json!({"session_id":"parent"})));
        opts["cache_scope_id"] = json!("override");
        assert_eq!(key(&opts), key(&json!({"session_id":"override"})));
        opts["cache_scope_id"] = json!("");
        assert_eq!(key(&opts), key(&json!({"session_id":"parent"})));
    }
    #[test]
    fn gateway_identity_is_never_sent() {
        let mut opts = json!({"session_id":"opaque1","cache_scope":{"has_store":true,"is_fork_child":false,"row_source":"cli","gateway_session_key":"private-route","generation":1}});
        let first = request(&opts);
        for field in [
            "private-route",
            "opaque1",
            "gateway_session_key",
            "generation",
            "cache_scope",
        ] {
            assert!(!first.to_string().contains(field));
        }
        opts["session_id"] = json!("opaque2");
        assert_eq!(first["prompt_cache_key"], key(&opts));
        opts["cache_scope"]["generation"] = json!(2);
        assert_ne!(first["prompt_cache_key"], key(&opts));
    }
    #[test]
    fn uncertain_gateway_identity_falls_back_to_session() {
        let expected = key(&json!({"session_id":"physical"}));
        let mut opt = json!({"session_id":"physical","cache_scope":{"gateway_session_key":"route","has_store":true}});
        assert_eq!(key(&opt), expected);
        opt["cache_scope"]["is_fork_child"] = json!(true);
        assert_eq!(key(&opt), expected);
        opt["cache_scope"]["is_fork_child"] = json!(false);
        assert_ne!(key(&opt), expected);
        opt["cache_scope"]["generation_read_failed"] = json!(true);
        assert_eq!(key(&opt), expected);
    }
    #[test]
    fn cron_runs_share_one_job_scope() {
        let key_for = |id: &str| key(&json!({"session_id":id}));
        assert_eq!(
            key_for("cron_weekly_scan_20261230_120000"),
            key_for("cron_weekly_scan_20261231_130000")
        );
        assert_ne!(
            key_for("cron_weekly_scan_20261230_120000"),
            key_for("cron_daily_scan_20261230_120000")
        );
    }
    #[test]
    fn both_transports_use_same_session_snapshot() {
        let messages = [
            json!({"role":"system","content":"rules"}),
            json!({"role":"user","content":"q"}),
        ];
        let options = json!({"session_id":"changed","supports_prompt_cache_key":true,"cache_scope":{"has_store":true,"lineage_root":"one"}});
        for transport in [
            &CodexTransport as &dyn ProviderTransport,
            &ChatCompletionsTransport,
        ] {
            let out = transport
                .build_kwargs("m", &messages, None, &options)
                .unwrap();
            assert_eq!(out["prompt_cache_key"], key(&options));
        }
    }
    #[test]
    fn only_first_instruction_affects_key() {
        let rows = [
            json!({"role":"developer","content":"rules"}),
            json!({"role":"system","content":"dynamic"}),
        ];
        let p = json!({"supports_prompt_cache_key":true});
        let out = ChatCompletionsTransport
            .build_kwargs("m", &rows, None, &p)
            .unwrap();
        assert_eq!(out["prompt_cache_key"], key(&p));
        let blocks = json!([{"type":"text","text":"指示"}]);
        assert_eq!(
            static_prompt_instructions(&[json!({"role":"system","content":blocks})]),
            blocks.to_string()
        );
    }
    #[test]
    fn explicit_keys_trim_bound_and_suppress_automatic_generation() {
        let mut opts = json!({"prompt_cache_key":"  short  "});
        assert_eq!(key(&opts), "short");
        opts["request_overrides"]["prompt_cache_key"] = json!("界".repeat(64));
        assert_eq!(key(&opts), "界".repeat(64));
        opts["request_overrides"]["prompt_cache_key"] = json!("界".repeat(65));
        assert_eq!(key(&opts).as_str().unwrap().len(), 28);
        opts["request_overrides"]["prompt_cache_key"] = json!("  ");
        assert!(key(&opts).is_null());
    }
    #[test]
    fn respects_model_opt_out_and_unsupported_parameters() {
        for opt in [
            json!({"prompt_cache_key":"manual","model_override":{"prompt_cache_key":false}}),
            json!({"model_override":{"unsupported_params":["prompt_cache_key"]}}),
        ] {
            assert!(key(&opt).is_null());
        }
    }
    #[test]
    fn tools_alone_are_static_but_user_content_is_not() {
        let messages = [json!({"role":"user","content":"q"})];
        let opts = json!({"supports_prompt_cache_key":true});
        let build = |tools: &[Value]| {
            build_api_request(&messages, tools, &opts).unwrap()["prompt_cache_key"].clone()
        };
        assert!(build(&[]).is_null());
        let a = json!({"name":"a"});
        let b = json!({"name":"b"});
        assert!(build(std::slice::from_ref(&a)).is_string());
        assert_eq!(build(&[a.clone(), b.clone()]), build(&[b, a]));
    }
}
