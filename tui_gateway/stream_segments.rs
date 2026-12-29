//! Wire identity of one turn's streamed reply, so a client can drop frames it
//! already applied. `offset` counts UTF-16 code units, as a JavaScript string does.

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicU64, Ordering};

/// Segment cursor of one turn: created at `message.start`, advanced by deltas and seals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnSegments {
    pub turn_id: String,
    pub segment: u64,
    pub offset: u64,
}

fn new_turn_id() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let seed = format!(
        "{now}:{}:{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    format!("{:x}", Sha256::digest(seed.as_bytes()))[..32].to_owned()
}

impl Default for TurnSegments {
    fn default() -> Self {
        Self {
            turn_id: new_turn_id(),
            segment: 0,
            offset: 0,
        }
    }
}

impl TurnSegments {
    fn stamp(&self, payload: &mut Map<String, Value>, event: &str) {
        payload.insert("turn_id".into(), self.turn_id.clone().into());
        if event != "message.start" {
            payload.insert("segment".into(), self.segment.into());
        }
        if event == "message.delta" {
            payload.insert("offset".into(), self.offset.into());
        }
    }
}

/// `payload` with the turn identity when `event` is a reply frame; anything else unchanged.
pub fn stamp_reply_frame(
    segments: Option<&mut TurnSegments>,
    event: &str,
    payload: Option<Map<String, Value>>,
) -> Option<Map<String, Value>> {
    let Some(segments) = segments else {
        return payload;
    };
    match (event, payload) {
        ("message.start", payload) => {
            let mut payload = payload.unwrap_or_default();
            segments.stamp(&mut payload, event);
            Some(payload)
        }
        ("message.interim", Some(mut payload)) => {
            segments.stamp(&mut payload, event);
            segments.segment += 1;
            segments.offset = 0;
            Some(payload)
        }
        ("message.delta", Some(mut payload)) => {
            if let Some(units) = payload
                .get("text")
                .and_then(Value::as_str)
                .map(|t| t.encode_utf16().count() as u64)
            {
                segments.stamp(&mut payload, event);
                segments.offset += units;
            }
            Some(payload)
        }
        (_, payload) => payload,
    }
}
