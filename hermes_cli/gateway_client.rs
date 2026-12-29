//! JSON-RPC framing over a caller-authorized, already bound gateway transport.
use super::{gateway_cli_commands, gateway_mutations};
use serde_json::{json, Value};
use std::collections::VecDeque;

pub const DEFAULT_RPC_TIMEOUT: u64 = 30;
pub const COMPRESS_RPC_TIMEOUT: u64 = 660;
pub const DEFAULT_MAX_FRAME_BYTES: usize = 8 << 20;
pub const EVENT_OVERFLOW_FRAMES: usize = 16384;
pub const EVENT_OVERFLOW_BYTES: usize = 8 << 20;

#[derive(Debug, PartialEq)]
pub enum Failure {
    NotSent,
    Disconnected,
    Timeout,
    Refusal {
        reason: String,
        code: Option<i64>,
        data: Value,
    },
}

impl Failure {
    pub fn reason(&self) -> &str {
        match self {
            Self::NotSent => "not_sent",
            Self::Disconnected => "disconnected_outcome_unknown",
            Self::Timeout => "timeout_outcome_unknown",
            Self::Refusal { reason, .. } => reason,
        }
    }

    pub fn unknown_method(&self) -> bool {
        matches!(
            self,
            Self::Refusal {
                code: Some(-32601),
                ..
            }
        ) || self.reason() == "unknown_method"
    }
}

pub fn rpc_error(error: &Value) -> Failure {
    fn scalar(v: &Value) -> bool {
        v.is_null()
            || v.is_boolean()
            || v.is_i64()
            || v.is_u64()
            || v.as_str()
                .is_some_and(|s| s.chars().count() <= 200 && !s.contains(char::is_control))
    }
    let mut data = json!({});
    if let Some(fields) = error["data"].as_object() {
        for (k, v) in fields {
            if data.as_object().unwrap().len() == 16 {
                break;
            }
            if k.chars().count() <= 64
                && !k.contains(char::is_control)
                && (scalar(v)
                    || v.as_array()
                        .is_some_and(|a| a.len() <= 16 && a.iter().all(scalar)))
            {
                data[k] = v.clone();
            }
        }
    }
    let reason = [error["message"].as_str(), data["reason"].as_str()]
        .into_iter()
        .flatten()
        .find(|s| {
            s.chars().count() <= 80
                && s.chars().any(char::is_alphanumeric)
                && s.chars().all(|c| c == '_' || c.is_alphanumeric())
        })
        .unwrap_or("request_failed")
        .to_owned();
    Failure::Refusal {
        reason,
        code: error["code"].as_i64(),
        data,
    }
}

/// Host enforces a single deadline across all frames, pins the owner and session,
/// and obtains human authorization before sending each exact request.
pub trait Transport {
    fn authorize(&self, method: &str, params: &Value) -> bool;
    fn request_id(&mut self) -> String;
    fn exchange(
        &mut self,
        request: &Value,
        timeout: u64,
        receive: &mut dyn FnMut(&[u8]) -> Result<bool, Failure>,
    ) -> Result<(), Failure>;
}

/// Implementations pin a validated owner and advance the epoch on every replacement.
pub trait BoundTransport: Transport {
    fn owner_epoch(&self) -> u64;
}

impl<T: BoundTransport> super::gateway_agent::Authorized for GatewayClient<T> {
    fn permits(&self, method: &str, args: &Value) -> bool {
        self.transport.owner_epoch() != 0
            && !sensitive(args)
            && self.transport.authorize(method, args)
    }
    fn epoch(&self) -> u64 {
        self.transport.owner_epoch()
    }
}

pub struct GatewayClient<T> {
    pub transport: T,
    sequence: u64,
    events: VecDeque<(Value, usize)>,
    bytes: usize,
    pub reply_surface_supported: bool,
    pub observe_computer_supported: bool,
}

fn sensitive(v: &Value) -> bool {
    match v {
        Value::Array(a) => a.iter().any(sensitive),
        Value::Object(m) => m.iter().any(|(k, v)| {
            let key = k.to_ascii_lowercase().replace(['-', '_'], "");
            matches!(
                key.as_str(),
                "apikey"
                    | "clientenv"
                    | "env"
                    | "headers"
                    | "authorization"
                    | "cookie"
                    | "password"
                    | "credentials"
                    | "token"
                    | "accesstoken"
                    | "secret"
                    | "refreshtoken"
                    | "ticket"
                    | "baseurl"
            ) || sensitive(v)
        }),
        _ => false,
    }
}

impl<T: Transport> GatewayClient<T> {
    pub fn new(transport: T) -> Self {
        Self {
            transport,
            sequence: 0,
            events: VecDeque::new(),
            bytes: 0,
            reply_surface_supported: false,
            observe_computer_supported: false,
        }
    }

    pub fn pop_event(&mut self) -> Option<Value> {
        let (v, size) = self.events.pop_front()?;
        self.bytes -= size;
        Some(v)
    }

    pub fn receive_event(&mut self, frame: Value) -> Result<(), Failure> {
        let size = frame.to_string().len();
        if size > DEFAULT_MAX_FRAME_BYTES
            || self.bytes + size > EVENT_OVERFLOW_BYTES
            || self.events.len() >= EVENT_OVERFLOW_FRAMES
        {
            return Err(Failure::Disconnected);
        }
        if frame["method"] == "event" && frame["params"]["type"] == "gateway.ready" {
            let p = &frame["params"]["payload"];
            self.reply_surface_supported = p["reply_surface"] == true;
            self.observe_computer_supported = p["observe_computer"] == true;
        }
        self.events.push_back((frame, size));
        self.bytes += size;
        Ok(())
    }

    pub fn call(
        &mut self,
        method: &str,
        params: Value,
        timeout: Option<u64>,
    ) -> Result<Value, Failure> {
        if !params.is_object() || sensitive(&params) || !self.transport.authorize(method, &params) {
            return Err(Failure::NotSent);
        }
        self.sequence = self.sequence.checked_add(1).ok_or(Failure::NotSent)?;
        let id = self.sequence;
        let req = json!({"jsonrpc":"2.0","method":method,"params":params,"id":id});
        if req.to_string().len() > DEFAULT_MAX_FRAME_BYTES {
            return Err(Failure::NotSent);
        }
        let mut answer = None;
        let mut held = Vec::new();
        let mut bytes = self.bytes;
        let available = EVENT_OVERFLOW_FRAMES - self.events.len();
        let result =
            self.transport
                .exchange(&req, timeout.unwrap_or(DEFAULT_RPC_TIMEOUT), &mut |raw| {
                    if raw.len() > DEFAULT_MAX_FRAME_BYTES {
                        return Err(Failure::Disconnected);
                    }
                    let frame: Value =
                        serde_json::from_slice(raw).map_err(|_| Failure::Disconnected)?;
                    if frame["id"] == id {
                        answer = Some(match frame.get("error") {
                            Some(e) => Err(rpc_error(e)),
                            None => Ok(frame.get("result").cloned().unwrap_or_else(|| json!({}))),
                        });
                        return Ok(true);
                    }
                    if frame["method"].is_string() {
                        bytes += raw.len();
                        if bytes > EVENT_OVERFLOW_BYTES || held.len() >= available {
                            return Err(Failure::Disconnected);
                        }
                        held.push(frame);
                    }
                    Ok(false)
                });
        for event in held {
            self.receive_event(event)?;
        }
        result?;
        answer.unwrap_or(Err(Failure::Disconnected))
    }
}

impl<T: Transport> gateway_mutations::Client for GatewayClient<T> {
    fn authorize(&self, session: &str, operation: &str) -> bool {
        self.transport.authorize(
            "session.mutate",
            &json!({"session_id":session,"operation":operation}),
        )
    }
    fn request_id(&mut self) -> String {
        self.transport.request_id()
    }
    fn rpc(&mut self, method: &str, params: &Value, timeout: Option<u64>) -> Result<Value, String> {
        self.call(method, params.clone(), timeout)
            .map_err(|e| e.reason().into())
    }
}

impl<T: Transport> gateway_cli_commands::Connection for GatewayClient<T> {
    fn call(
        &mut self,
        method: &str,
        args: Value,
    ) -> Result<Value, gateway_cli_commands::GatewayClientError> {
        self.call(method, args, None)
            .map_err(|e| gateway_cli_commands::GatewayClientError {
                message: e.reason().into(),
                detail: None,
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_refusals_and_sensitive_fields() {
        let err = rpc_error(&json!({"message":"remote text","code":-32601,
            "data":{"reason":"unsupported_command","raw":{"nested":true}}}));
        assert_eq!(err.reason(), "unsupported_command");
        assert!(err.unknown_method());
        assert!(sensitive(&json!({"policy":{"api_key":"excluded"}})));
        assert!(!sensitive(&json!({"session_id":"a","text":"hello"})));
    }
}
