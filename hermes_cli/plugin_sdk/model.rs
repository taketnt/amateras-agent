use serde_json::{json, Value};
const EFFORT: &[&str] = &["none", "minimal", "low", "medium", "high", "xhigh", "max"];
const CARRIERS: &[&str] = &[
    "reasoning_effort",
    "output_config",
    "extra_body.reasoning_effort",
    "extra_body.reasoning",
    "reasoning",
];
type Result<T> = std::result::Result<T, &'static str>;
pub struct ReplyView {
    pub remaining: usize,
    pub characters: usize,
}
impl Default for ReplyView {
    fn default() -> Self {
        Self {
            remaining: 32768,
            characters: 1048576,
        }
    }
}
impl ReplyView {
    pub fn read(&mut self, value: &Value) -> Result<Value> {
        self.read_field(value, "reply", 0)
    }
    pub fn read_field(&mut self, value: &Value, field: &str, depth: usize) -> Result<Value> {
        self.remaining = self
            .remaining
            .checked_sub(1)
            .ok_or("oversize model reply")?;
        if depth > 16 {
            return Err("oversize model reply");
        }
        match value {
            Value::String(s) => {
                self.characters = self
                    .characters
                    .checked_sub(s.chars().count())
                    .ok_or("oversize model reply")?;
                Ok(value.clone())
            }
            Value::Array(values) => values
                .iter()
                .map(|v| self.read_field(v, field, depth + 1))
                .collect::<Result<Vec<_>>>()
                .map(Value::Array),
            Value::Object(obj) => {
                let fields=match field{
    "reply"=>"id model choices output usage content stop_reason",
    "choices"=>"index finish_reason message logprobs",
    "message"=>"role content tool_calls refusal name",
    "content"=>"type text name id token logprob top_logprobs bytes",
    "output"=>"type id role content name arguments call_id status",
    "tool_calls"=>"type name id function index",
    "function"=>"name arguments",
    "logprobs"=>"content refusal tokens token_logprobs top_logprobs text_offset",
    "top_logprobs"=>"token logprob bytes",
    "usage"=>"prompt_tokens completion_tokens total_tokens input_tokens output_tokens cache_read_input_tokens cache_creation_input_tokens prompt_tokens_details completion_tokens_details input_tokens_details output_tokens_details",
    "prompt_tokens_details"=>"cached_tokens audio_tokens",
    "completion_tokens_details"=>"reasoning_tokens audio_tokens accepted_prediction_tokens rejected_prediction_tokens",
    "input_tokens_details"=>"cached_tokens",
    "output_tokens_details"=>"reasoning_tokens",

                    _=>return Err("unexpected structured value")
                };
                let mut out = json!({});
                for key in fields.split_whitespace() {
                    if let Some(v) = obj.get(key) {
                        out[key] = self.read_field(v, key, depth + 1)?;
                    }
                }
                Ok(out)
            }
            _ => Ok(value.clone()),
        }
    }
}
const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
fn encode(data: &[u8]) -> String {
    let mut s = String::with_capacity(data.len().div_ceil(3) * 4);
    for part in data.chunks(3) {
        let word = u32::from_be_bytes([
            0,
            part[0],
            part.get(1).copied().unwrap_or(0),
            part.get(2).copied().unwrap_or(0),
        ]);
        for i in 0..4 {
            s.push(if i > part.len() {
                '='
            } else {
                ALPHABET[((word >> (18 - 6 * i)) & 63) as usize] as char
            });
        }
    }
    s
}
fn decode(data: &str) -> Result<Vec<u8>> {
    let bytes = data.as_bytes();
    if bytes.len() % 4 != 0 {
        return Err("invalid base64 length");
    }
    let mut output = Vec::with_capacity(bytes.len() / 4 * 3);
    for (index, chunk) in bytes.chunks_exact(4).enumerate() {
        let pad = if chunk[3] != b'=' {
            0
        } else if chunk[2] == b'=' {
            2
        } else {
            1
        };
        if pad != 0 && index + 1 != bytes.len() / 4 {
            return Err("unexpected padding");
        }
        let mut n = 0u32;
        for &b in &chunk[..4 - pad] {
            n = (n << 6)
                | ALPHABET
                    .iter()
                    .position(|v| *v == b)
                    .ok_or("invalid base64 data")? as u32;
        }
        let word = (n << (pad * 6)).to_be_bytes();
        output.extend_from_slice(&word[1..4 - pad]);
    }
    Ok(output)
}
fn convert_blobs(request: &Value, restore: bool) -> Result<Value> {
    if !request.is_object() {
        return Err("expected a model request");
    }
    let mut out = request.clone();
    for message in out
        .get_mut("messages")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        for block in message
            .get_mut("content")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            for ptr in ["/image/source/bytes", "/reasoningContent/redactedContent"] {
                let Some(v) = block.pointer_mut(ptr) else {
                    continue;
                };
                if restore {
                    *v = json!(decode(v.as_str().ok_or("expected a base64 string")?)?);
                } else if let Some(a) = v.as_array() {
                    let data = a
                        .iter()
                        .map(|n| {
                            n.as_u64()
                                .and_then(|v| u8::try_from(v).ok())
                                .ok_or("invalid blob byte")
                        })
                        .collect::<Result<Vec<_>>>()?;
                    *v = json!(encode(&data));
                }
            }
        }
    }
    Ok(out)
}
/// Only the two SDK binary fields use arrays of byte values internally. JSON object keys are already strings.
pub fn request_view(request: &Value) -> Result<Value> {
    convert_blobs(request, false)
}
pub fn restore_blobs(request: &Value) -> Result<Value> {
    convert_blobs(request, true)
}
pub fn reasoning_view(request: &Value) -> Value {
    for &carrier in CARRIERS {
        let mut v = request;
        for k in carrier.split('.') {
            v = &v[k];
        }
        if v.is_null() || v == "" {
            continue;
        }
        let (effort, enabled) = if v.is_object() {
            if v["effort"].is_null() && v["enabled"].is_null() {
                continue;
            }
            (v["effort"].as_str(), v["enabled"].as_bool())
        } else if carrier.ends_with("reasoning_effort") {
            (v.as_str(), None)
        } else {
            continue;
        };
        return json!({"effort_carrier":carrier,"effort":effort.filter(|v|EFFORT.contains(v)),"reasoning_enabled":enabled});
    }
    json!({"effort_carrier":null,"effort":null,"reasoning_enabled":null})
}
pub fn apply_effort(request: &mut Value, edit: &Value, original: &Value) -> Result<()> {
    let fields = edit.as_object().ok_or("expected reasoning edit")?;
    if fields.len() != 3
        || !["carrier", "effort", "enabled"]
            .iter()
            .all(|k| fields.contains_key(*k))
    {
        return Err("unexpected reasoning edit");
    }
    let original_view = reasoning_view(original);
    let carrier = if edit["carrier"].is_null() {
        original_view["effort_carrier"]
            .as_str()
            .unwrap_or("reasoning_effort")
    } else {
        edit["carrier"].as_str().ok_or("invalid carrier")?
    };
    if !CARRIERS.contains(&carrier) {
        return Err("invalid carrier");
    }
    let effort = &edit["effort"];
    let enabled = &edit["enabled"];
    if !effort.is_null() && !effort.as_str().is_some_and(|v| EFFORT.contains(&v)) {
        return Err("invalid effort");
    }
    if !enabled.is_null() && (!enabled.is_boolean() || !carrier.ends_with("reasoning")) {
        return Err("invalid reasoning.enabled");
    }
    let mut parts: Vec<_> = carrier.split('.').collect();
    if !carrier.ends_with("reasoning_effort") {
        parts.push("effort");
    }
    let field = parts.pop().ok_or("missing field")?;
    let mut target = request.as_object_mut().ok_or("expected request")?;
    for k in parts {
        if target.get(k).is_none_or(Value::is_null) {
            if effort.is_null() && enabled.is_null() {
                return Ok(());
            }
            target.insert(k.into(), json!({}));
        }
        target = target
            .get_mut(k)
            .and_then(Value::as_object_mut)
            .ok_or("expected a reasoning object")?;
    }
    if effort.is_null() {
        target.remove(field);
    } else {
        target.insert(field.into(), effort.clone());
    }
    if !enabled.is_null() {
        target.insert("enabled".into(), enabled.clone());
    }
    Ok(())
}
crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    ReplyView {
        remaining => 32768,
        characters => 1048576,
    }
}

crate::native::inputs::fields! {
    Request {
        extra_body,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Value {
        effort,
        enabled,
    }
}

crate::native::inputs::required! {
    Data {
        carrier,
        effort,
        enabled,
    }
    Request {
        messages,
    }
    View {
        messages,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Request {
        messages ["messages"],
    }
    View {
        messages ["messages"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    View {
        logit_bias,
    }
}

crate::native::inputs::assign! {
    Target {
        set_enabled ["enabled"],
    }
    View {
        set_logit_bias ["logit_bias"],
        set_messages ["messages"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip_binary() {
        let req = json!({"messages":[{"content":[{"image":{"source":{"bytes":[0,255]}}},{"reasoningContent":{"redactedContent":[1]}}]}]});
        let wire = request_view(&req).unwrap();
        assert_eq!(
            wire["messages"][0]["content"][0]["image"]["source"]["bytes"],
            "AP8="
        );
        assert_eq!(restore_blobs(&wire).unwrap(), req);
        assert!(decode("AA=A").is_err());
    }
    #[test]
    fn nested_effort() {
        let original = json!({"extra_body":{"reasoning":{"enabled":false,"other":5}}});
        let mut req = original.clone();
        apply_effort(
            &mut req,
            &json!({"effort":"high","enabled":true,"carrier":null}),
            &original,
        )
        .unwrap();
        assert_eq!(
            req["extra_body"]["reasoning"],
            json!({"enabled":true,"other":5,"effort":"high"})
        );
    }
    #[test]
    fn filters_and_limits() {
        let mut view = ReplyView {
            remaining: 2,
            characters: 1,
        };
        assert_eq!(
            view.read(&json!({"id":"あ","unknown":"hidden"})).unwrap(),
            json!({"id":"あ"})
        );
        assert!(view.read(&Value::Null).is_err());
    }
}
