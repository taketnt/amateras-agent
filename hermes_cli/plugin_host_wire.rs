//! Bounded newline JSON frames for a local, bidirectional host channel.
use crate::tools::mcp::transport::sensitive_arguments;
use serde_json::{json, Map, Value};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

pub const PROTOCOL_VERSION: u64 = 1;
pub const MAX_FRAME_BYTES: usize = 8 << 20;
const TAGS: &[&str] = &[
    "__record__",
    "__bytes__",
    "__opaque__",
    "__callable__",
    "__object__",
    "__handle__",
    "__dict__",
];

fn transform(v: &Value, decoding: bool, depth: u8) -> Result<Value, &'static str> {
    if depth > 80 {
        return Err("host value too deep");
    }
    match v {
        Value::Array(items) => items
            .iter()
            .map(|v| transform(v, decoding, depth + 1))
            .collect::<Result<Vec<_>, _>>()
            .map(Value::Array),
        Value::Object(map) => {
            let tagged = TAGS.iter().any(|k| map.contains_key(*k));
            let fields = if decoding && tagged {
                if map.len() == 1 && map.contains_key("__dict__") {
                    map["__dict__"]
                        .as_object()
                        .ok_or("invalid plain dictionary")?
                } else if map.contains_key("__record__") {
                    return transform(
                        map.get("fields").ok_or("missing record fields")?,
                        true,
                        depth + 1,
                    );
                } else {
                    return Err("unsupported host reference or binary value");
                }
            } else {
                map
            };
            let mut out = Map::new();
            for (key, val) in fields {
                out.insert(key.clone(), transform(val, decoding, depth + 1)?);
            }
            if !decoding && tagged {
                Ok(json!({"__dict__":out}))
            } else {
                Ok(Value::Object(out))
            }
        }
        _ => Ok(v.clone()),
    }
}

pub fn encode(value: &Value) -> Result<Value, &'static str> {
    if sensitive_arguments(value) {
        return Err("sensitive host value");
    }
    transform(value, false, 0)
}

pub fn decode(value: &Value) -> Result<Value, &'static str> {
    let data = transform(value, true, 0)?;
    if sensitive_arguments(&data) {
        return Err("sensitive host value");
    }
    Ok(data)
}

pub fn frame(message: &Value) -> Result<Vec<u8>, &'static str> {
    if !message.is_object() || sensitive_arguments(message) {
        return Err("invalid host message");
    }
    let mut bytes = serde_json::to_vec(message).map_err(|_| "invalid JSON")?;
    if bytes.len() >= MAX_FRAME_BYTES {
        return Err("host frame too large");
    }
    bytes.push(b'\n');
    Ok(bytes)
}

pub fn parse_frame(bytes: &[u8]) -> Result<Value, &'static str> {
    if bytes.len() > MAX_FRAME_BYTES
        || !bytes.ends_with(b"\n")
        || bytes[..bytes.len() - 1].contains(&b'\n')
    {
        return Err("expected a single bounded frame");
    }
    let v: Value = serde_json::from_slice(bytes).map_err(|_| "invalid JSON")?;
    if !v.is_object() || sensitive_arguments(&v) {
        return Err("invalid host message");
    }
    Ok(v)
}

#[derive(Default)]
pub struct Channel {
    sequence: u64,
    pending: BTreeMap<u64, (String, Instant)>,
    closed: bool,
}

impl Channel {
    pub fn request(
        &mut self,
        owner: &str,
        method: &str,
        params: &Value,
        origin: Option<u64>,
        now: Instant,
        timeout: Duration,
    ) -> Result<(u64, Vec<u8>), &'static str> {
        if self.closed
            || owner.is_empty()
            || method.is_empty()
            || !params.is_object()
            || self.pending.len() >= 1024
        {
            return Err("host unavailable");
        }
        let deadline = now.checked_add(timeout).ok_or("invalid host deadline")?;
        let id = self
            .sequence
            .checked_add(1)
            .ok_or("host request exhausted")?;
        let data =
            frame(&json!({"id":id,"method":method,"params":encode(params)?,"origin":origin}))?;
        self.sequence = id;
        self.pending.insert(id, (owner.into(), deadline));
        Ok((id, data))
    }

    pub fn owner(&self, origin: u64, now: Instant) -> Option<&str> {
        self.pending
            .get(&origin)
            .filter(|(_, end)| now < *end)
            .map(|(o, _)| o.as_str())
    }

    pub fn result_of(
        &mut self,
        owner: &str,
        reply: &Value,
        now: Instant,
    ) -> Result<Value, &'static str> {
        let id = reply["id"].as_u64().ok_or("missing host request id")?;
        if self.owner(id, now) != Some(owner) || reply.get("method").is_some() {
            return Err("late or foreign host reply");
        }
        self.pending.remove(&id);
        if reply.get("error").is_some() {
            return Err("remote plugin failed");
        }
        decode(reply.get("result").ok_or("missing host result")?)
    }

    pub fn expire(&mut self, now: Instant) {
        self.pending.retain(|_, (_, end)| now < *end);
    }

    pub fn retire(&mut self, owner: &str) {
        self.pending.retain(|_, (o, _)| o.as_str() != owner);
    }

    pub fn close(&mut self) {
        self.closed = true;
        self.pending.clear();
    }
}

crate::native::failure::named! {
    PluginHostUnavailable: ["RuntimeError", "Exception"],
    PluginHostUnsupported: ["RuntimeError", "Exception"],
    HostCallableReleased: ["LookupError", "Exception"],
}

crate::native::inputs::fields! {
    Message {
        id,
        method,
        origin,
        params || {},
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Error {
        base || "",
        developer_detail || "",
        message || "",
        module,
        retry_hint || "",
        type_field ["type"] || "",
    }
    Reply {
        result,
    }
}

pub const MAX_DEPTH: usize = 80;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Value {
        fields,
        repr || "",
    }
}

crate::native::inputs::required! {
    Payload {
        type_field ["type"],
    }
    Reply {
        error,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Message {
        method ["method"],
    }
    Reply {
        error ["error"],
    }
}

crate::native::inputs::assign! {
    Payload {
        set_base ["base"],
        set_module ["module"],
        set_reason ["reason"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_tags_remain_data_and_foreign_replies_do_not_steal_slots() {
        let original = json!({"__object__":42,"nested":[{"__record__":"a"}]});
        assert_eq!(decode(&encode(&original).unwrap()).unwrap(), original);
        assert!(decode(&json!({"__callable__":1})).is_err());
        let mut c = Channel::default();
        let now = Instant::now();
        let (id, wire) = c
            .request("a", "hello", &json!({}), None, now, Duration::from_secs(1))
            .unwrap();
        assert_eq!(parse_frame(&wire).unwrap()["id"], id);
        let r = json!({"id":id,"result":1});
        assert!(c.result_of("b", &r, now).is_err());
        assert_eq!(c.result_of("a", &r, now), Ok(json!(1)));
        assert!(c.result_of("a", &r, now).is_err());
    }
}
