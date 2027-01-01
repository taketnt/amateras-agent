//! Preserve provider-declared assistant metadata without leaking it to incompatible routes.
use super::reasoning_promotion::is_signed_thinking_block;
pub type ReplayFn<'a> = dyn FnMut(&CarrierMap) -> Result<CarrierMap, String> + 'a;
use serde_json::{json, Map, Value};

pub const CARRIER_TYPE: &str = "amateras.native_assistant";
const EXTRA: &str = "extra_content";

#[derive(Default, Clone)]
pub struct CarrierKeys {
    pub opaque: Vec<String>,
    pub text: Vec<String>,
}
pub fn declared_carrier_keys(profiles: &[Value]) -> CarrierKeys {
    fn keys(profiles: &[Value], name: &str) -> Vec<String> {
        let mut out = Vec::new();
        for key in profiles
            .iter()
            .filter_map(|p| p[name].as_str())
            .filter(|k| !k.is_empty())
        {
            if !out.iter().any(|v| v == key) {
                out.push(key.to_owned());
            }
        }
        out
    }
    CarrierKeys {
        opaque: keys(profiles, "message_carrier_opaque"),
        text: keys(profiles, "message_carrier_text"),
    }
}
pub fn field<'a>(obj: &'a Value, name: &str) -> &'a Value {
    [obj, &obj["model_extra"], &obj["provider_data"]]
        .into_iter()
        .find_map(|v| v.get(name).filter(|v| !v.is_null()))
        .unwrap_or(&Value::Null)
}
fn google(extra: &Value) -> &Value {
    if extra["google"].is_object() {
        &extra["google"]
    } else {
        extra
    }
}
pub fn thought_signature(extra: &Value) -> Option<&str> {
    google(extra)["thought_signature"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
}
pub fn is_google_thought_delta(delta: &Value) -> bool {
    google(field(delta, EXTRA))["thought"] == true
}
pub(super) fn flatten(content: &Value) -> String {
    fn text(v: &Value) -> Option<&str> {
        if super::turn_response_intake::is_non_visible_part(v) {
            return None;
        }
        v.as_str().or_else(|| v["text"].as_str())
    }
    match content {
        Value::Array(items) => items.iter().filter_map(text).collect(),
        other => text(other).unwrap_or_default().to_owned(),
    }
}

pub(super) fn has_signed_content(content: &Value) -> bool {
    content
        .as_array()
        .is_some_and(|parts| parts.iter().any(is_signed_thinking_block))
        || is_signed_thinking_block(content)
}

pub(super) fn refusal_replacement(message: &Value) -> Option<&str> {
    let refusal = field(message, "refusal")
        .as_str()
        .filter(|s| !s.trim().is_empty())?;
    let calls = message["tool_calls"].as_array().is_some_and(|a| {
        a.iter().any(|tc| {
            tc["function"]["name"]
                .as_str()
                .is_some_and(|name| !name.is_empty())
        })
    });
    (!calls
        && message["content"]
            .as_str()
            .is_none_or(|s| s.trim().is_empty()))
    .then_some(refusal)
}
pub fn route_google_thought(
    delta: &Value,
    content: &Value,
    mut reasoning: Option<String>,
) -> (String, Option<String>) {
    let text = flatten(content);
    if !text.is_empty() && is_google_thought_delta(delta) {
        reasoning.get_or_insert_with(String::new).push_str(&text);
        return (String::new(), reasoning);
    }
    (text, reasoning)
}
pub fn typed_block_reasoning(content: &Value, include_signed: bool) -> String {
    let mut parts = Vec::new();
    for block in content.as_array().into_iter().flatten() {
        if !include_signed && is_signed_thinking_block(block) {
            return String::new();
        }
        if matches!(block["type"].as_str(), Some("thinking" | "reasoning")) {
            let mut text = flatten(&block["thinking"]);
            if text.is_empty() {
                text = flatten(&block["text"]);
            }
            let text = text.trim().to_owned();
            if !text.is_empty() && !parts.contains(&text) {
                parts.push(text);
            }
        }
    }
    parts.join("\n\n")
}
pub fn replay_message_parts(message: &mut Value) -> (String, String) {
    let (name, mut reason) = ["reasoning_content", "reasoning"]
        .into_iter()
        .find_map(|k| {
            field(message, k)
                .as_str()
                .filter(|s| !s.is_empty())
                .map(|s| (k, s.to_owned()))
        })
        .unwrap_or(("reasoning_content", String::new()));
    let content = &message["content"];
    let text = if content.is_string() || content.is_array() {
        super::turn_response_intake::coerce_content_text(content)
    } else {
        String::new()
    };
    if !text.is_empty() && is_google_thought_delta(message) {
        if reason.is_empty() {
            reason = typed_block_reasoning(content, false);
        }
        reason.push_str(&text);
        message[name] = json!(reason);
        message["content"] = Value::Null;
        return (String::new(), reason);
    }
    if refusal_replacement(message).is_some() {
        return (String::new(), reason);
    }
    if reason.is_empty() {
        reason = typed_block_reasoning(content, false);
    }
    (text, reason)
}

pub fn carrier_record(message: &Value, keys: &CarrierKeys) -> Option<Value> {
    let mut record = Map::new();
    if let Some(signature) = thought_signature(field(message, EXTRA)) {
        record.insert(
            EXTRA.into(),
            json!({"google":{"thought_signature":signature}}),
        );
    }
    for key in keys.opaque.iter().chain(&keys.text) {
        if let Some(value) = field(message, key).as_str().filter(|v| !v.is_empty()) {
            record.insert(key.clone(), json!(value));
        }
    }
    if record.is_empty() {
        return None;
    }
    record.insert("type".into(), json!(CARRIER_TYPE));
    Some(Value::Object(record))
}

#[derive(Default)]
pub struct StreamCarriers {
    keys: CarrierKeys,
    signature: Option<String>,
    opaque: Map<String, Value>,
    parts: std::collections::BTreeMap<String, String>,
}
impl StreamCarriers {
    pub fn new(keys: CarrierKeys) -> Self {
        Self {
            keys,
            ..Self::default()
        }
    }
    pub fn feed(&mut self, delta: &Value, mut reasoning: Option<String>) -> Option<String> {
        if let Some(sig) = thought_signature(field(delta, EXTRA)) {
            self.signature = Some(sig.into());
        }
        for k in &self.keys.opaque {
            if let Some(value) = field(delta, k).as_str().filter(|v| !v.is_empty()) {
                self.opaque.insert(k.clone(), json!(value));
            }
        }
        for k in &self.keys.text {
            if let Some(value) = field(delta, k).as_str().filter(|v| !v.is_empty()) {
                self.parts.entry(k.clone()).or_default().push_str(value);
                reasoning.get_or_insert_with(|| value.into());
            }
        }
        reasoning
    }
    pub fn apply(&self, response: &mut Value) {
        let Some(msg) = response
            .get_mut("choices")
            .and_then(|v| v.get_mut(0))
            .and_then(|v| v.get_mut("message"))
            .and_then(Value::as_object_mut)
        else {
            return;
        };
        if let Some(sig) = &self.signature {
            msg.insert(EXTRA.into(), json!({"google":{"thought_signature":sig}}));
        }
        msg.extend(self.opaque.clone());
        for (k, value) in &self.parts {
            msg.insert(k.clone(), json!(value));
        }
    }
}

pub type CarrierMap = Map<String, Value>;
/// The host supplies the route's replay hook. An error discards the entire
/// batch of hook results, including any returned before the failure.
pub fn shape_wire_carriers(
    messages: &[Value],
    keys: &CarrierKeys,
    gemini: bool,
    keep_fn_sig: bool,
    mut replay: Option<&mut ReplayFn<'_>>,
) -> Vec<Value> {
    let mut out = messages.to_vec();
    let mut updates = Vec::new();
    for (i, msg) in out.iter_mut().enumerate() {
        if msg["role"] != "assistant" {
            continue;
        }
        let Some(map) = msg.as_object_mut() else {
            continue;
        };
        let mut values = Map::new();
        if let Some(items) = map
            .get_mut("reasoning_details")
            .and_then(Value::as_array_mut)
        {
            items.retain(|item| {
                if !is_record(item) {
                    return true;
                }
                if let Some(record) = item.as_object() {
                    values.extend(record.clone());
                }
                false
            });
            if !values.is_empty() && items.is_empty() {
                map.remove("reasoning_details");
            }
        }
        let mut names: Vec<_> = values
            .keys()
            .filter(|k| k.as_str() != "type")
            .cloned()
            .collect();
        names.push(EXTRA.into());
        names.extend(keys.opaque.iter().chain(&keys.text).cloned());
        for k in names {
            if k != EXTRA && !custom_key(&k) && !super::api_request_hooks::is_sensitive_hook_key(&k)
            {
                continue;
            }
            for container in ["provider_data", "model_extra"] {
                if let Some(nested) = map.get_mut(container).and_then(Value::as_object_mut) {
                    if let Some(v) = nested.remove(&k).filter(|v| !v.is_null()) {
                        values.insert(k.clone(), v);
                    }
                    if nested.is_empty() {
                        map.remove(container);
                    }
                }
            }
            if let Some(v) = map.remove(&k) {
                values.insert(k, v);
            }
        }
        if !keep_fn_sig {
            if let Some(calls) = map.get_mut("tool_calls").and_then(Value::as_array_mut) {
                for call in calls {
                    if let Some(f) = call.get_mut("function").and_then(Value::as_object_mut) {
                        f.remove("thought_signature");
                    }
                }
            }
        }
        if gemini {
            if let Some(extra) = values.get(EXTRA).filter(|v| !v.is_null()) {
                map.insert(EXTRA.into(), extra.clone());
            }
        }
        if !values.is_empty() {
            if let Some(hook) = replay.as_deref_mut() {
                match hook(&values) {
                    Ok(fields) => updates.push((i, fields)),
                    Err(_) => {
                        updates.clear();
                        replay = None;
                    }
                }
            }
        }
    }
    for (i, fields) in updates {
        if let Some(msg) = out[i].as_object_mut() {
            msg.extend(fields);
        }
    }
    out
}

/// Route-local declarations describe fields outside the normal assistant
/// schema. Never allow profile metadata to replace a structural field.
fn custom_key(key: &str) -> bool {
    !key.trim().is_empty()
        && !super::api_request_hooks::is_sensitive_hook_key(key)
        && !matches!(
            key,
            "role"
                | "name"
                | "type"
                | "content"
                | "tool_calls"
                | "tool_call_id"
                | "function_call"
                | "finish_reason"
                | "reasoning_details"
                | "reasoning_content"
                | "reasoning"
                | "refusal"
                | "extra_content"
                | "model_extra"
                | "provider_data"
                | "api_content"
        )
}
pub fn active_keys(options: &Value) -> CarrierKeys {
    let mut keys = declared_carrier_keys(std::slice::from_ref(&options["profile"]));
    keys.opaque.retain(|key| custom_key(key));
    keys.text
        .retain(|key| custom_key(key) && !keys.opaque.contains(key));
    keys
}

/// Keep a replay-only copy so a later route can recognize and remove even
/// fields declared by a profile that is no longer installed.
pub fn remember_carriers(message: &mut Value, keys: &CarrierKeys) {
    if message["role"] != "assistant" {
        return;
    }
    let Some(record) = carrier_record(message, keys) else {
        return;
    };
    if message["reasoning_details"].is_null() {
        message["reasoning_details"] = json!([]);
    }
    if let Some(details) = message["reasoning_details"].as_array_mut() {
        details.retain(|d| !is_record(d));
        details.push(record);
    }
}
pub(crate) fn has_record(message: &Value) -> bool {
    message["role"] == "assistant"
        && message["reasoning_details"]
            .as_array()
            .is_some_and(|details| details.iter().any(is_record))
}
fn is_record(v: &Value) -> bool {
    v["type"] == CARRIER_TYPE || v["type"] == "hermes.native_assistant"
}

pub(crate) fn gemini_route(options: &Value) -> bool {
    let model = options["model"]
        .as_str()
        .unwrap_or_default()
        .to_ascii_lowercase();
    model.contains("gemini")
        || model.contains("gemma")
        || matches!(
            options["provider"]
                .as_str()
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase()
                .as_str(),
            "gemini" | "vertex"
        )
        || super::request_compat::gemini_endpoint(options["base_url"].as_str().unwrap_or_default())
}

pub fn for_request(rows: &[Value], options: &Value) -> Vec<Value> {
    let profile = &options["profile"];
    let active = active_keys(options);
    let mut known = declared_carrier_keys(
        options["profiles"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default(),
    );
    known.opaque.retain(|k| custom_key(k));
    known.text.retain(|k| custom_key(k));
    known.opaque.extend(active.opaque.iter().cloned());
    known.text.extend(active.text.iter().cloned());
    let mut replay = |values: &CarrierMap| {
        Ok(active
            .opaque
            .iter()
            .chain(&active.text)
            .filter_map(|key| {
                let s = values.get(key)?.as_str().filter(|s| !s.is_empty())?;
                Some((key.clone(), Value::String(s.to_owned())))
            })
            .collect())
    };
    shape_wire_carriers(
        rows,
        &known,
        gemini_route(options),
        profile["replays_function_thought_signature"] == true,
        Some(&mut replay),
    )
}

crate::native::records::snapshot! {
    pub struct WireRoute {
        model: serde_json::Value,
        base_url: String,
        gemini: bool,
        profile: serde_json::Value,
        keep_fn_sig: bool,
        keys: Vec<String>,
        scope: serde_json::Value,
    }
}

crate::native::inputs::fields! {
    Extra {
        google,
        thought,
    }
    Msg {
        reasoning_details,
        role,
        tool_calls,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Block {
        text || "",
        thinking,
        type_field ["type"],
    }
}

pub const REPLAY_PLANS_MAX: usize = 512;

crate::native::inputs::required! {
    Tc {
        function,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Block {
        thinking_or_text ["thinking", "text"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Google {
        thought,
    }
    Tc {
        function,
    }
}

crate::native::inputs::edits! {
    Out {
        pop_reasoning_details remove ["reasoning_details"] => null,
    }
}

crate::native::inputs::assign! {
    Out {
        set_reasoning_details ["reasoning_details"],
        set_tool_calls ["tool_calls"],
    }
}

crate::native::inputs::checks! {
    Extra {
        thought_is_true ["thought"] eq => true,
    }
    Google {
        thought_is_true ["thought"] eq => true,
    }
    Msg {
        role_is_not_assistant ["role"] ne => "assistant",
    }
}

#[cfg(test)]
mod wire_tests {
    use super::*;
    fn route() -> Value {
        json!({"model":"alpha","profile":{"message_carrier_text":"trace_text","message_carrier_opaque":"trace_blob"}})
    }
    #[test]
    fn live_fields_override_snapshots_without_rewriting_history() {
        let rows = [
            json!({"role":"assistant","content":"ok","trace_blob":"current",
            "model_extra":{"trace_text":"live"},"provider_data":{"trace_text":"old","other":1},
            "reasoning_details":[{"type":CARRIER_TYPE,"trace_blob":"stale","trace_text":"stale"},{"type":"reasoning.text","text":"ordinary"}]}),
        ];
        let out = for_request(&rows, &route());
        assert_eq!(out[0]["trace_blob"], "current");
        assert_eq!(out[0]["trace_text"], "live");
        assert_eq!(out[0]["provider_data"], json!({"other":1}));
        assert!(out[0].get("model_extra").is_none());
        assert_eq!(
            out[0]["reasoning_details"],
            json!([{"type":"reasoning.text","text":"ordinary"}])
        );
        assert_eq!(rows[0]["reasoning_details"][0]["trace_blob"], "stale");
    }
    #[test]
    fn resumed_signature_follows_gemini_host_or_model() {
        let row = json!({"role":"assistant","content":"ok","reasoning_details":[{"type":"hermes.native_assistant","extra_content":{"google":{"thought_signature":"sig"}}}]});
        for opts in [
            json!({"model":"google/gemma-3"}),
            json!({"model":"GEMINI"}),
            json!({"provider":" Vertex "}),
            json!({"base_url":"https://region.aiplatform.googleapis.com/v1"}),
        ] {
            let out = for_request(std::slice::from_ref(&row), &opts);
            assert_eq!(
                out[0]["extra_content"]["google"]["thought_signature"],
                "sig"
            );
            assert!(out[0].get("reasoning_details").is_none());
        }
        let out = for_request(
            &[row],
            &json!({"base_url":"https://aiplatform.googleapis.com.example.test/v1"}),
        );
        assert_eq!(out[0], json!({"role":"assistant","content":"ok"}));
    }
    #[test]
    fn no_structural_or_auth_fields_from_profile() {
        for key in [
            "content",
            "role",
            "type",
            "authorization",
            "token",
            "tool_calls",
            "reasoning_details",
            "extra_content",
        ] {
            let keys = active_keys(&json!({"profile":{"message_carrier_opaque":key}}));
            assert!(keys.opaque.is_empty());
        }
        let rows = [
            json!({"role":"assistant","content":"ok","reasoning_details":[{"type":CARRIER_TYPE,"role":"system","content":"bad","tool_calls":[{}]}]}),
        ];
        assert_eq!(
            for_request(&rows, &route())[0],
            json!({"role":"assistant","content":"ok"})
        );
    }
    #[test]
    fn removed_profile_fields_are_not_sent_on_resume() {
        let mut row = json!({"role":"assistant","content":"ok","trace_blob":"opaque","trace_text":"readable"});
        let keys = active_keys(&route());
        remember_carriers(&mut row, &keys);
        remember_carriers(&mut row, &keys);
        assert_eq!(row["reasoning_details"].as_array().unwrap().len(), 1);
        let saved =
            json!({"role":"assistant","content":"ok","reasoning_details":row["reasoning_details"]});
        let resumed = for_request(std::slice::from_ref(&saved), &route());
        assert_eq!(resumed[0]["trace_blob"], "opaque");
        assert_eq!(resumed[0]["trace_text"], "readable");
        for value in [row, saved] {
            let out =
                crate::agent::turn_api_request::build_api_request(&[value], &[], &Value::Null)
                    .unwrap();
            assert_eq!(
                out["messages"][0],
                json!({"role":"assistant","content":"ok"})
            );
        }
    }
    #[test]
    fn declarations_strip_foreign_live_keys_only_from_assistants() {
        let opts = json!({"profiles":[{"message_carrier_opaque":"foreign"}]});
        let rows = [
            json!({"role":"user","content":"q","foreign":"user"}),
            json!({"role":"assistant","content":"a","foreign":"private"}),
        ];
        let out = for_request(&rows, &opts);
        assert_eq!(out[0], rows[0]);
        assert!(out[1].get("foreign").is_none());
    }
    #[test]
    fn function_and_tool_signatures_have_independent_policies() {
        let history = [
            json!({"role":"assistant","tool_calls":[{"id":"t","function":{"name":"x","arguments":"{}","thought_signature":"inner"},"extra_content":{"google":{"thought_signature":"outer"}}}]}),
        ];
        for (outer, inner) in [(false, false), (false, true), (true, false), (true, true)] {
            let opts = json!({"model":"m","profile":{"replays_function_thought_signature":inner,"replays_tool_call_signatures":outer}});
            let out =
                crate::agent::turn_api_request::build_api_request(&history, &[json!({})], &opts)
                    .unwrap();
            let tool = &out["messages"][0]["tool_calls"][0];
            assert_eq!(tool.get("extra_content").is_some(), outer);
            assert_eq!(tool["function"].get("thought_signature").is_some(), inner);
        }
    }
    #[test]
    fn replay_hook_failure_discards_all_updates() {
        let rows = vec![json!({"role":"assistant","trace_blob":"private"}); 3];
        let mut calls = 0;
        let mut replay = |v: &CarrierMap| {
            calls += 1;
            if calls == 2 {
                Err("failed".into())
            } else {
                Ok(v.clone())
            }
        };
        let out = shape_wire_carriers(
            &rows,
            &active_keys(&route()),
            false,
            false,
            Some(&mut replay),
        );
        assert_eq!(calls, 2);
        assert!(out.iter().all(|r| r.get("trace_blob").is_none()));
    }
}
