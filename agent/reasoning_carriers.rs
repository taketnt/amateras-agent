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
fn flatten(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(items) => items
            .iter()
            .filter(|v| {
                !matches!(
                    v["type"].as_str(),
                    Some("reasoning" | "thinking" | "redacted_thinking")
                )
            })
            .filter_map(|v| v.as_str().or_else(|| v["text"].as_str()))
            .collect(),
        Value::Object(_) => content["text"].as_str().unwrap_or_default().to_owned(),
        _ => String::new(),
    }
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
    let text = flatten(content);
    if !text.is_empty() && is_google_thought_delta(message) {
        if reason.is_empty() {
            reason = typed_block_reasoning(content, false);
        }
        reason.push_str(&text);
        message[name] = json!(reason);
        message["content"] = Value::Null;
        return (String::new(), reason);
    }
    let refusal = field(message, "refusal")
        .as_str()
        .is_some_and(|s| !s.trim().is_empty());
    let calls = message["tool_calls"]
        .as_array()
        .is_some_and(|a| a.iter().any(|v| v.is_object()));
    if refusal && !calls && content.as_str().is_none_or(|s| s.trim().is_empty()) {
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
            if let Some(index) = items
                .iter()
                .position(|b| b["type"] == CARRIER_TYPE || b["type"] == "hermes.native_assistant")
            {
                if let Value::Object(record) = items.remove(index) {
                    values = record;
                }
                if items.is_empty() {
                    map.remove("reasoning_details");
                }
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
            if matches!(
                k.as_str(),
                "role" | "content" | "tool_calls" | "reasoning_details"
            ) {
                continue;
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
