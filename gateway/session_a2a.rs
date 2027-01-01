//! Exact A2A conversation identity. Only an authenticated gateway supplies authority.
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fmt::Write;

pub struct Actor<'a> {
    pub profile: &'a str,
    pub principal: &'a str,
    pub capabilities: BTreeSet<&'a str>,
}
#[derive(Clone)]
pub struct Forward {
    identity: [String; 4],
    pub input_id: String,
    pub text: String,
}
impl Forward {
    pub fn admit(actor: &Actor<'_>, profile: &str, params: &Value) -> Result<Self, &'static str> {
        if actor.profile != profile {
            return Err("profile_mismatch");
        }
        if actor.principal.is_empty()
            || !["session:create", "session:submit", "session:read"]
                .iter()
                .all(|c| actor.capabilities.contains(c))
        {
            return Err("permission_denied");
        }
        let fields = params
            .as_object()
            .filter(|m| m.len() == 6)
            .ok_or("invalid_params")?;
        let read = |key: &str| {
            fields
                .get(key)
                .and_then(Value::as_str)
                .filter(|s| {
                    (!s.is_empty() || key == "tenant")
                        && s.chars().count() <= if key == "text" { 1048576 } else { 1024 }
                })
                .map(str::to_owned)
                .ok_or("invalid_params")
        };
        Ok(Self {
            identity: [
                read("agent")?,
                read("tenant")?,
                read("peer")?,
                read("context_id")?,
            ],
            input_id: read("input_id")?,
            text: read("text")?,
        })
    }
    pub fn key(&self) -> String {
        let mut ascii = String::new();
        for c in json!(self.identity).to_string().chars() {
            if c.is_ascii() && c != '\u{7f}' {
                ascii.push(c);
            } else {
                for unit in c.encode_utf16(&mut [0; 2]) {
                    let _ = write!(ascii, "\\u{unit:04x}");
                }
            }
        }
        format!("a2a:{:x}", Sha256::digest(ascii))
    }
    pub fn build_forward_policy(&self, request_id: &str) -> Value {
        json!({"source":"a2a","platform":"a2a","request_json":json!({"source":"a2a","a2a_identity":self.identity,"request_id":request_id}).to_string()})
    }
}
pub fn forward_author(policy: &Value) -> Option<Value> {
    if policy["source"] != "a2a" || policy["platform"] != "a2a" {
        return None;
    }
    let request: Value = serde_json::from_str(policy["request_json"].as_str()?).ok()?;
    let identity = request["a2a_identity"].as_array()?;
    if request["source"] != "a2a" || identity.len() != 4 || !identity.iter().all(Value::is_string) {
        return None;
    }
    Some(json!({"id":identity[2],"name":identity[2],"is_bot":true}))
}
pub fn is_forward_policy(policy: &Value) -> bool {
    forward_author(policy).is_some()
}
pub fn completion(event: &Value, admission_id: &str) -> bool {
    let p = &event["params"];
    p["type"] == "message.complete" && p["payload"]["admission_id"] == admission_id
}
pub trait Owner {
    /// Pin generation and deduplicate input_id under the same authenticated principal.
    fn submit_once(
        &mut self,
        principal: &str,
        key: &str,
        request: &Forward,
    ) -> Result<Value, String>;
}
pub fn forward(
    owner: &mut impl Owner,
    actor: &Actor<'_>,
    profile: &str,
    params: &Value,
) -> Result<Value, String> {
    let request = Forward::admit(actor, profile, params)?;
    owner.submit_once(actor.principal, &request.key(), &request)
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Frame {
        payload || {},
        type_field ["type"],
    }
}

crate::native::inputs::required! {
    Params {
        agent,
        context_id,
        input_id,
        text,
    }
    Receipt {
        admission_id,
        status,
    }
    Ref {
        session_id,
    }
    Request {
        a2a_identity,
        source,
    }
    Saved {
        result,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Event {
        params || {},
    }
}

crate::native::inputs::checks! {
    Frame {
        type_is_message_complete ["type"] eq => "message.complete",
    }
}
