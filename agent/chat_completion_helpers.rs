//! Provider-neutral request accounting, SSE errors and chat delta assembly.
use super::chat_completion_helpers_tool_calls::ToolCallAccumulator;
use serde_json::{json, Value};
pub const HIGH_EFFORT_SILENCE_FLOOR_SECONDS: f64 = 300.;
pub const CODEX_FIRST_PROGRESS_TIMEOUT_SECONDS: f64 = 300.;
fn chars(v: &Value, cost: usize) -> usize {
    match v {
        Value::Null => 0,
        Value::Object(map) => match v["type"].as_str() {
            Some("image" | "input_image" | "image_url")
                if ["image_url", "image", "source", "file_id"]
                    .iter()
                    .any(|&k| map.contains_key(k)) =>
            {
                cost * 4 + v["text"].as_str().unwrap_or_default().chars().count()
            }
            Some("video_url") => cost * 4 * 32,
            _ => map
                .iter()
                .map(|(k, x)| k.chars().count() + 6 + chars(x, cost))
                .sum(),
        },
        Value::Array(a) => a.iter().map(|x| chars(x, cost) + 2).sum(),
        Value::String(s) => s.chars().count(),
        _ => v.to_string().len(),
    }
}
pub fn estimate_request_context_tokens(payload: &Value) -> usize {
    estimate_with_image_cost(payload, 1500)
}
pub fn estimate_with_image_cost(p: &Value, cost: usize) -> usize {
    let count = |v: &Value| chars(v, cost.min(1_000_000));
    let total = if let Some(a) = p.as_array() {
        a.iter().map(count).sum::<usize>()
    } else if let Some(a) = p["messages"].as_array() {
        a.iter().map(count).sum::<usize>() + count(&p["tools"])
    } else if p.get("input").is_some() {
        count(&p["input"]) + count(&p["instructions"]) + count(&p["tools"])
    } else if let Some(map) = p.as_object() {
        map.values().map(count).sum()
    } else {
        count(p)
    };
    total / 4
}
pub fn openai_codex_stale_timeout_floor(tokens: usize) -> f64 {
    match tokens {
        100001.. => 1200.,
        50001.. => 900.,
        10001.. => 600.,
        _ => 0.,
    }
}
pub fn bound_openai_codex_stale_timeout(base: f64, tokens: usize) -> f64 {
    let hard = std::env::var("AMATERAS_CODEX_HARD_TIMEOUT_SECONDS")
        .ok()
        .and_then(|s| s.parse::<f64>().ok())
        .unwrap_or(1500.);
    let timeout = base.max(openai_codex_stale_timeout_floor(tokens));
    if hard > 0. {
        timeout.min(hard)
    } else {
        timeout
    }
}
pub fn scale_stale_timeout_for_context(base: f64, tokens: usize) -> f64 {
    match tokens {
        100001.. => base.max(300.),
        50001.. => base.max(240.),
        _ => base,
    }
}
fn status(v: &Value) -> Option<u16> {
    if let Some(n) = v.as_u64().filter(|n| (100..600).contains(n)) {
        return Some(n as u16);
    }
    v.as_str()?
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|s| s.len() == 3)
        .filter_map(|s| s.parse::<u16>().ok())
        .find(|n| (100..600).contains(n))
}
fn payload_status(p: &Value) -> Option<u16> {
    let keys = ["status_code", "status", "http_status"];
    keys.iter()
        .find_map(|&k| status(&p[k]))
        .or_else(|| keys.iter().find_map(|&k| status(&p["error"][k])))
        .or_else(|| status(&p["error"]["code"]))
        .or_else(|| status(&p["code"]))
}
pub fn parse_provider_sse_events(text: &str) -> Vec<Value> {
    let mut events = Vec::new();
    let mut event = Value::Null;
    let mut comments = Vec::<Value>::new();
    let mut data = Vec::new();
    let mut fields = json!({});
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    for line in text.split('\n').chain(std::iter::once("")) {
        if line.is_empty() {
            if !event.is_null() || !comments.is_empty() || !data.is_empty() || fields != json!({}) {
                let code = comments.iter().find_map(status).or_else(|| {
                    ["status", "status_code", "http_status"]
                        .iter()
                        .find_map(|&k| status(&fields[k]))
                });
                events.push(json!({"event":event,"data":data.join("\n"),"comments":comments,"fields":fields,"status_code":code}));
                event = Value::Null;
                data.clear();
                comments.clear();
                fields = json!({});
            }
        } else if let Some(s) = line.strip_prefix(':') {
            comments.push(s.trim().into());
        } else if let Some((key, v)) = line.split_once(':') {
            let value = v.strip_prefix(' ').unwrap_or(v);
            match key.trim().to_lowercase().as_str() {
                "event" => event = value.trim().into(),
                "data" => data.push(value),
                k => fields[k] = value.into(),
            }
        } else {
            fields[line.trim().to_lowercase()] = "".into();
        }
    }
    events
}
#[derive(Debug, Clone)]
pub struct ProviderStreamError {
    pub status_code: Option<u16>,
    pub body: Value,
    pub raw_text: String,
}
fn error_body(p: &Value, code: Option<u16>) -> Value {
    if p["error"].is_object() {
        return p.clone();
    }
    let first = |keys: &[&str]| {
        keys.iter().find_map(|&k| match &p[k] {
            Value::Null => None,
            Value::String(s) if s.is_empty() => None,
            Value::String(s) => Some(s.clone()),
            v => Some(v.to_string()),
        })
    };
    let code = first(&["code", "error_code", "type"]).unwrap_or_else(|| {
        code.map_or_else(|| "provider_stream_error".into(), |n| format!("HTTP_{n}"))
    });
    let msg = first(&["message", "error_description", "error"])
        .unwrap_or_else(|| "Provider stream returned an error event.".into());
    let mut err = json!({"message":msg,"code":code});
    for k in ["request_id", "param", "type"] {
        if !p[k].is_null() {
            err[k] = p[k].clone();
        }
    }
    json!({"error":err})
}
pub fn provider_stream_error_from_text(
    text: &str,
    finish: Option<&str>,
) -> Option<ProviderStreamError> {
    if text.trim().is_empty()
        || !matches!(
            finish.unwrap_or_default().to_lowercase().as_str(),
            "error" | "error_finish"
        )
    {
        return None;
    }
    let parse = |s: &str| {
        serde_json::from_str::<Value>(s)
            .ok()
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({}))
    };
    let error = |p: &Value, code| ProviderStreamError {
        status_code: code,
        body: error_body(p, code),
        raw_text: text.chars().take(4096).collect(),
    };
    for event in parse_provider_sse_events(text) {
        let p = parse(event["data"].as_str().unwrap_or_default());
        let code = status(&event["status_code"]).or_else(|| payload_status(&p));
        if code.is_some_and(|n| n >= 400)
            || event["event"]
                .as_str()
                .is_some_and(|v| v.eq_ignore_ascii_case("error"))
            || p["error"].is_string()
            || p["error"].is_object()
            || (!p["message"].is_null()
                && (!p["code"].is_null() || !p["error_code"].is_null() || code.is_some()))
        {
            return Some(error(&p, code));
        }
    }
    let p = parse(text);
    Some(error(&p, payload_status(&p)))
}
#[derive(Default)]
pub struct ChatStream {
    pub text: String,
    pub reasoning: String,
    pub model: String,
    pub id: String,
    pub usage: Value,
    pub finish_reason: Option<String>,
    pub tools: ToolCallAccumulator,
}
impl ChatStream {
    /// Names of newly started calls, once per accumulated slot.
    pub fn feed(&mut self, chunk: &Value) -> Vec<String> {
        if let Some(id) = chunk["id"].as_str() {
            self.id = id.to_owned();
        }
        if let Some(m) = chunk["model"].as_str() {
            self.model = m.to_owned();
        }
        if !chunk["usage"].is_null() {
            self.usage = chunk["usage"].clone();
        }
        let choice = &chunk["choices"][0];
        if let Some(f) = choice["finish_reason"].as_str().filter(|s| !s.is_empty()) {
            self.finish_reason = Some(f.into());
        }
        let delta = &choice["delta"];
        if let Some(t) = delta["content"]
            .as_str()
            .or_else(|| delta["refusal"].as_str())
        {
            self.text.push_str(t);
        }
        if let Some(r) = delta["reasoning_content"]
            .as_str()
            .or_else(|| delta["reasoning"].as_str())
        {
            self.reasoning.push_str(r);
        }
        delta["tool_calls"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|tc| self.tools.feed(tc))
            .collect()
    }
    /// Never publish a partially assembled tool call as executable.
    pub fn finish(mut self) -> Result<Value, ProviderStreamError> {
        if let Some(err) =
            provider_stream_error_from_text(&self.text, self.finish_reason.as_deref())
        {
            return Err(err);
        }
        let mut calls = vec![];
        let mut dropped = vec![];
        for call in self.tools.materialize().values() {
            let name = call["function"]["name"].as_str().unwrap_or_default();
            let args = call["function"]["arguments"].as_str().unwrap_or_default();
            if name.trim().is_empty()
                || !matches!(
                    self.finish_reason.as_deref(),
                    Some("tool_calls" | "stop" | "function_call")
                )
                || !serde_json::from_str::<Value>(args).is_ok_and(|v| v.is_object())
            {
                dropped.push(name.to_owned());
                continue;
            }
            let mut entry = call.clone();
            if let Some(sig) = call["thought_signature"].as_str() {
                entry["function"]["thought_signature"] = sig.into();
            }
            calls.push(entry);
        }
        if !dropped.is_empty() {
            calls.clear();
            self.finish_reason = Some("length".into());
        }
        let message = json!({"role":"assistant","content":self.text,"reasoning_content":self.reasoning,
            "tool_calls":(!calls.is_empty()).then_some(calls)});
        Ok(
            json!({"model":self.model,"id":self.id,"usage":self.usage,"_dropped_tool_names":(!dropped.is_empty()).then_some(dropped),
            "choices":[{"index":0,"message":message,"finish_reason":self.finish_reason}]}),
        )
    }
}
