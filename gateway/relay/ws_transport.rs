//! Connection-generation state and bounded protocol frames. The host handles all I/O.
use super::{
    descriptor::CapabilityDescriptor,
    redial_backoff::RedialBackoff,
    transport::{Endpoint, RelayTransport},
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
pub const HANDSHAKE_TIMEOUT_S: f64 = 30.0;
pub const OUTBOUND_TIMEOUT_S: f64 = 30.0;
pub const MAX_FRAME_BYTES: usize = 1_048_576;
pub enum Event {
    Ready(String),
    Inbound {
        event: Value,
        buffer: Option<String>,
    },
    Result {
        id: String,
        result: Value,
    },
    Interrupt {
        session: String,
        chat: String,
    },
    Idle,
    Ignored,
}
struct Request {
    platform: String,
    deadline: f64,
}
pub struct WebSocketRelayTransport {
    endpoint: Endpoint,
    generation: u64,
    started: Option<f64>,
    revoked: bool,
    idling: bool,
    sequence: u64,
    descriptors: BTreeMap<String, CapabilityDescriptor>,
    pending: BTreeMap<String, Request>,
    inbound: BTreeSet<String>,
    pub backoff: RedialBackoff,
}
fn project(raw: &Value, fields: &[&str]) -> Value {
    let mut out = json!({});
    for &name in fields {
        let v = &raw[name];
        if v.is_boolean() || v.is_string() || v.is_number() {
            out[name] = v.clone();
        }
    }
    out
}
fn inbound(raw: &Value, platform: &str) -> Option<Value> {
    let mut source = project(
        &raw["source"],
        &[
            "platform",
            "chat_id",
            "chat_type",
            "chat_name",
            "user_id",
            "user_name",
            "user_display_name",
            "thread_id",
            "scope_id",
            "parent_chat_id",
            "message_id",
        ],
    );
    if source["chat_id"].as_str()?.trim().is_empty()
        || source["user_id"].as_str()?.trim().is_empty()
    {
        return None;
    }
    source["delivered_via_upstream_relay"] = true.into();
    let mut event = project(raw, &["text", "message_type", "message_id"]);
    event["source"] = source;
    event["allow_gateway_control"] = false.into();
    if platform == "slack" {
        let text = raw["text"].as_str().unwrap_or("").trim();
        if text.split_whitespace().next() == Some("/amateras") {
            let payload = text.trim_start_matches("/amateras").trim();
            let command = match payload.split_whitespace().next() {
                None => "/help".to_string(),
                Some("compact") => format!("/compress{}", &payload[7..]),
                _ => payload.into(),
            };
            event["message_type"] = if command.starts_with('/') {
                "command"
            } else {
                "text"
            }
            .into();
            event["text"] = command.into();
        }
    }
    Some(event)
}
fn uncertain(id: &str) -> Value {
    json!({"requestId":id,"success":false,"delivery":"uncertain","error":"Delivery not confirmed"})
}
impl WebSocketRelayTransport {
    pub fn new(endpoint: Endpoint) -> Self {
        Self {
            endpoint,
            generation: 0,
            started: None,
            revoked: false,
            idling: false,
            sequence: 0,
            descriptors: BTreeMap::new(),
            pending: BTreeMap::new(),
            inbound: BTreeSet::new(),
            backoff: RedialBackoff::default(),
        }
    }
    /// Only after the host has verified the exact endpoint, pinned TLS connection and peer.
    pub fn connected(&mut self, url: &str, verified: bool, now: f64) -> Option<u64> {
        if !verified
            || self.endpoint.url() != url
            || self.started.is_some()
            || self.revoked
            || !now.is_finite()
        {
            return None;
        }
        self.generation = self.generation.checked_add(1)?;
        self.started = Some(now);
        Some(self.generation)
    }
    pub fn handshake_expired(&self, now: f64) -> bool {
        self.descriptors.is_empty() && self.started.is_some_and(|s| now - s >= HANDSHAKE_TIMEOUT_S)
    }
    pub fn expire(&mut self, now: f64) -> Vec<Value> {
        let mut lost = Vec::new();
        self.pending.retain(|id, r| {
            if r.deadline <= now {
                lost.push(uncertain(id));
                false
            } else {
                true
            }
        });
        lost
    }
    pub fn handle_frame(&mut self, generation: u64, bytes: &[u8], now: f64) -> Option<Event> {
        if self.generation != generation
            || bytes.len() > MAX_FRAME_BYTES
            || !now.is_finite()
            || now < self.started?
            || self.handshake_expired(now)
        {
            return None;
        }
        let frame: Value = serde_json::from_slice(bytes).ok()?;
        match frame["type"].as_str()? {
            "descriptor" => {
                let raw = &frame["descriptor"];
                let platform = raw["platform"].as_str()?;
                let bot = self.endpoint.bot(platform)?;
                if frame.get("botId").is_some_and(|v| v != bot) {
                    return None;
                }
                let descriptor = CapabilityDescriptor::from_json(&raw.to_string()).ok()?;
                self.descriptors.insert(platform.into(), descriptor);
                self.backoff.connection_up(generation, now);
                Some(Event::Ready(platform.into()))
            }
            "inbound" if !self.idling => {
                let raw = &frame["event"];
                let platform = raw["source"]["platform"].as_str()?;
                if !self.is_platform_ready(platform)
                    || frame
                        .get("botId")
                        .is_some_and(|v| v.as_str() != self.endpoint.bot(platform))
                {
                    return None;
                }
                let event = inbound(raw, platform)?;
                let buffer = frame["bufferId"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                if let Some(id) = &buffer {
                    if id.len() > 256
                        || self.inbound.len() >= 4096
                        || !self.inbound.insert(id.clone())
                    {
                        return None;
                    }
                }
                Some(Event::Inbound { event, buffer })
            }
            "outbound_result" => {
                let id = frame["requestId"].as_str()?;
                let pending = self.pending.get(id)?;
                if frame
                    .get("platform")
                    .is_some_and(|p| p.as_str() != Some(pending.platform.as_str()))
                {
                    return None;
                }
                let raw = &frame["result"];
                let result = if now >= pending.deadline || !raw["success"].is_boolean() {
                    uncertain(id)
                } else {
                    project(
                        raw,
                        &[
                            "success",
                            "message_id",
                            "delivery",
                            "retry_after",
                            "permanent",
                            "uncertain",
                            "never_sent",
                        ],
                    )
                };
                self.pending.remove(id);
                Some(Event::Result {
                    id: id.into(),
                    result,
                })
            }
            "interrupt_inbound" if !self.descriptors.is_empty() => Some(Event::Interrupt {
                session: frame["session_key"].as_str()?.into(),
                chat: frame["chat_id"].as_str()?.into(),
            }),
            "going_idle_ack" if self.idling => Some(Event::Idle),
            _ => Some(Event::Ignored),
        }
    }
    pub fn acknowledge(&mut self, generation: u64, id: &str, admitted: bool) -> Option<Value> {
        if generation != self.generation || !self.inbound.remove(id) || !admitted {
            return None;
        }
        Some(json!({"type":"inbound_ack","bufferId":id}))
    }
    pub fn go_idle(&mut self) -> Option<Value> {
        if self.descriptors.is_empty()
            || self.idling
            || !self.pending.is_empty()
            || !self.inbound.is_empty()
        {
            return None;
        }
        self.idling = true;
        Some(json!({"type":"going_idle"}))
    }
    pub fn connection_lost(&mut self, generation: u64, code: Option<u16>, now: f64) -> Vec<Value> {
        if generation != self.generation {
            return vec![];
        }
        self.disconnect(code, now)
    }
}
impl RelayTransport for WebSocketRelayTransport {
    fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }
    fn descriptor_for_platform(&self, p: &str) -> Option<&Value> {
        self.descriptors.get(p).map(CapabilityDescriptor::as_value)
    }
    fn send_outbound(&mut self, p: &str, action: &Value, now: f64) -> Result<Value, &'static str> {
        if !self.is_platform_ready(p)
            || self.idling
            || !now.is_finite()
            || now < self.started.ok_or("closed")?
            || self.pending.len() >= 4096
        {
            return Err("relay unavailable");
        }
        let bot = self.endpoint.bot(p).ok_or("unsupported platform")?;
        let op = action["op"].as_str().ok_or("missing operation")?;
        if !self.descriptors.get(p).is_some_and(|d| d.supports_op(op)) {
            return Err("unsupported operation");
        }
        let data = project(
            action,
            &[
                "op",
                "chat_id",
                "message_id",
                "text",
                "thread_id",
                "reply_to",
            ],
        );
        if &data != action
            || data["chat_id"].as_str().is_none_or(|s| s.trim().is_empty())
            || !matches!(
                data["op"].as_str(),
                Some("send" | "follow_up" | "edit" | "get_chat_info")
            )
        {
            return Err("unsupported action");
        }
        self.sequence = self.sequence.checked_add(1).ok_or("sequence exhausted")?;
        let id = format!("{:016x}{:016x}", self.generation, self.sequence);
        let frame =
            json!({"type":"outbound","requestId":id,"action":data,"platform":p,"botId":bot});
        if frame.to_string().len() > MAX_FRAME_BYTES {
            return Err("oversized frame");
        }
        self.pending.insert(
            id,
            Request {
                platform: p.into(),
                deadline: now + OUTBOUND_TIMEOUT_S,
            },
        );
        Ok(frame)
    }
    fn disconnect(&mut self, code: Option<u16>, now: f64) -> Vec<Value> {
        if self.started.take().is_none() {
            return Vec::new();
        }
        self.backoff.connection_down(self.generation, code, now);
        self.revoked |= code == Some(4401);
        self.idling = false;
        self.descriptors.clear();
        self.inbound.clear();
        std::mem::take(&mut self.pending)
            .into_keys()
            .map(|id| uncertain(&id))
            .collect()
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new(
        "AMATERAS_GATEWAY_ADAPTER_DISCONNECT_TIMEOUT",
        InputType::Number,
        None,
    )]
};

crate::native::records::record! {
    pub struct PassthroughForward {
        platform: String,
        bot_id: String,
        method: String,
        path: String,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
        profile: Option<String> => null,
    }
}

pub fn matches_ambiguous_on_reader_exit_ops(value: &str) -> bool {
    matches!(value, "send_media")
}

pub fn matches_reconnect_delivery_ops(value: &str) -> bool {
    matches!(
        value,
        "send" | "send_media" | "follow_up" | "edit" | "prompt"
    )
}
