//! Cross-platform validation and partial-delivery accounting. No process environment changes.
use serde_json::{json, Value};
pub const WEBHOOK_REPLAY_WINDOW_SECONDS: u64 = 300;
pub fn bearer_token(raw: &str) -> &str {
    raw.strip_prefix("Bearer ").unwrap_or("").trim()
}
pub fn timestamp_fresh(raw: &str, now: f64, window: f64) -> bool {
    now.is_finite()
        && window.is_finite()
        && raw
            .trim()
            .parse::<i64>()
            .is_ok_and(|t| (now - t as f64).abs() <= window)
}
/// Supply a local constant-time verifier from the host.
pub fn secrets_match(
    provided: &str,
    expected: &str,
    compare: impl FnOnce(&[u8], &[u8]) -> bool,
) -> bool {
    !expected.is_empty()
        && !provided.is_empty()
        && compare(provided.as_bytes(), expected.as_bytes())
}
pub fn coerce_port(value: &Value, default: u16) -> u16 {
    value
        .as_u64()
        .and_then(|i| i.try_into().ok())
        .or_else(|| value.as_str()?.trim().parse().ok())
        .unwrap_or(default)
}
pub fn decode_json_list_literal(raw: &str) -> Option<Vec<Value>> {
    serde_json::from_str(raw).ok()
}
pub fn send_error(error: &str, nothing_sent: bool) -> Value {
    let mut v = json!({"error":error});
    if nothing_sent {
        v["retryable"] = true.into();
    }
    v
}
pub fn request_never_left(chain: &[&str]) -> bool {
    chain.iter().any(|e| {
        matches!(
            *e,
            "ConnectError"
                | "ConnectTimeout"
                | "PoolTimeout"
                | "ClientConnectorError"
                | "ClientConnectorDNSError"
                | "ClientProxyConnectionError"
                | "ConnectionTimeoutError"
                | "ConnectionRefusedError"
        )
    })
}
pub const DELIVERED: &str = "delivered";
pub const PARTIAL: &str = "partial";
pub const UNCERTAIN: &str = "uncertain";
pub const NONE: &str = "none";
pub fn delivery_state(result: &Value) -> &'static str {
    if result["error"].is_null() || result["error"] == "" || result["error"] == false {
        return DELIVERED;
    }
    match result["delivery"].as_str() {
        Some(PARTIAL) => PARTIAL,
        Some(UNCERTAIN) => UNCERTAIN,
        Some(NONE) => NONE,
        _ if result["retryable"] == true => NONE,
        _ => UNCERTAIN,
    }
}
pub fn delivered_message_ids(result: &Value) -> Vec<String> {
    result["delivered_message_ids"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|v| !v.is_null())
        .map(|v| {
            v.as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| v.to_string())
        })
        .collect()
}
#[derive(Default)]
pub struct DeliveryOutcome {
    pub message_ids: Vec<String>,
    pub has_landed: bool,
    pub is_ambiguous: bool,
}
impl DeliveryOutcome {
    pub fn landed(&mut self, id: Option<&str>) {
        self.has_landed = true;
        if let Some(id) = id {
            self.message_ids.push(id.into());
        }
    }
    pub fn ambiguous(&mut self) {
        self.is_ambiguous = true;
    }
    pub fn split_fields(&self) -> Value {
        if self.message_ids.len() > 1 {
            json!({"delivered_message_ids":self.message_ids})
        } else {
            json!({})
        }
    }
    pub fn failure(&self, mut error: Value, never_sent: bool) -> Value {
        if !error.is_object() {
            error = send_error("Invalid delivery result", false);
        }
        let mut ids = Vec::new();
        for id in self
            .message_ids
            .iter()
            .cloned()
            .chain(delivered_message_ids(&error))
        {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        let state = if self.has_landed || !ids.is_empty() || error["delivery"] == PARTIAL {
            PARTIAL
        } else if self.is_ambiguous
            || error["delivery"] == UNCERTAIN
            || !(never_sent || error["delivery"] == NONE)
        {
            UNCERTAIN
        } else {
            NONE
        };
        if let Some(map) = error.as_object_mut() {
            map.remove("retryable");
            map.remove("delivered_message_ids");
        }
        error["delivery"] = state.into();
        if !ids.is_empty() {
            error["delivered_message_ids"] = ids.into();
        }
        if state == NONE && error["permanent"] != true {
            error["retryable"] = true.into();
        }
        error
    }
}
/// Refresh only public policy keys, atomically and within one owner's profile.
#[derive(Default)]
pub struct LiveGate {
    generation: Option<u64>,
    extra: Value,
}
impl LiveGate {
    pub fn extra(&self) -> &Value {
        &self.extra
    }
    pub fn refresh(
        &mut self,
        generation: u64,
        load: impl FnOnce() -> Result<Value, String>,
    ) -> Result<bool, String> {
        if self.generation.is_some_and(|v| v >= generation) {
            return Ok(false);
        }
        let config = load()?;
        if !config["extra"].is_object() {
            return Err("invalid platform policy".into());
        }
        let settings = crate::gateway::platform_adapter::platform_settings(&config);
        self.extra = settings.extra().clone();
        self.generation = Some(generation);
        Ok(true)
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Error {
        delivery,
    }
    Result {
        delivered_message_ids,
        delivery,
        error,
        retryable,
    }
}

crate::native::inputs::required! {
    Result {
        delivery,
    }
}

crate::native::inputs::assign! {
    Out {
        set_delivered_message_ids ["delivered_message_ids"],
        set_delivery ["delivery"],
    }
    Seed {
        set_home_channel ["home_channel"],
    }
}
