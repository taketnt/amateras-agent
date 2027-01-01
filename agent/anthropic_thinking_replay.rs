//! Session-local rejected signature suppression. Persist only fingerprint sets.
use super::{
    anthropic_message_convert::assistant_replay_carrier,
    anthropic_thinking_policy::anthropic_thinking_route,
};
pub type PatchFn<'a> = dyn FnMut(&str, Value) + 'a;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

const CARRIERS: [&str; 3] = [
    "reasoning_details",
    "anthropic_content_blocks",
    "_anthropic_content_blocks",
];
pub const MODEL_CONFIG_KEY: &str = "_anthropic_rejected_thinking";
pub type Rejected = BTreeSet<String>;

pub fn fingerprint(block: &Value) -> Option<String> {
    let kind = block["type"].as_str()?;
    let key = match kind {
        "thinking" => "signature",
        "redacted_thinking" => "data",
        _ => return None,
    };
    let value = block[key].as_str().filter(|s| !s.is_empty())?;
    Some(format!(
        "{:x}",
        Sha256::digest(format!("{kind}\0{value}").as_bytes())
    ))
}
pub fn tracks_rejected_thinking(mode: &str, url: &str, model: &str) -> bool {
    mode == "anthropic_messages" && anthropic_thinking_route(url, model) == "native"
}
pub fn rejected_thinking_fingerprints(config: &Value) -> Rejected {
    config[MODEL_CONFIG_KEY]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
        .collect()
}
pub fn strip_rejected_thinking(message: &mut Value, rejected: Option<&Rejected>) -> usize {
    let mirror = if message["role"] == "assistant" {
        assistant_replay_carrier(message)
            .1
            .iter()
            .filter(|b| b["type"] == "thinking")
            .filter_map(|b| b["thinking"].as_str())
            .filter(|v| !v.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n")
    } else {
        String::new()
    };
    let Some(map) = message.as_object_mut() else {
        return 0;
    };
    let mut removed = 0;
    for key in CARRIERS {
        let Some(blocks) = map.get_mut(key).and_then(Value::as_array_mut) else {
            continue;
        };
        let before = blocks.len();
        blocks.retain(|b| {
            !matches!(b["type"].as_str(), Some("thinking" | "redacted_thinking"))
                || rejected.is_some_and(|set| !fingerprint(b).is_some_and(|id| set.contains(&id)))
        });
        removed += before - blocks.len();
        if blocks.is_empty() {
            map.remove(key);
        }
    }
    if removed > 0 && !mirror.is_empty() {
        for key in ["reasoning", "reasoning_content"] {
            if map.get(key).and_then(Value::as_str) == Some(mirror.as_str()) {
                map.remove(key);
            }
        }
    }
    removed
}

pub struct SessionReplay {
    session_id: String,
    rejected: Rejected,
}
impl SessionReplay {
    pub fn restore(session_id: &str, config: &Value) -> Self {
        Self {
            session_id: session_id.into(),
            rejected: rejected_thinking_fingerprints(config),
        }
    }
    pub fn apply_rejected_thinking_suppression(
        &self,
        messages: &mut [Value],
        mode: &str,
        url: &str,
        model: &str,
    ) -> usize {
        if self.rejected.is_empty() || !tracks_rejected_thinking(mode, url, model) {
            return 0;
        }
        messages
            .iter_mut()
            .map(|m| strip_rejected_thinking(m, Some(&self.rejected)))
            .sum()
    }
    pub fn remember_rejected_thinking(
        &mut self,
        messages: &mut [Value],
        clear_usage_anchor: impl FnOnce(),
        patch: Option<&mut PatchFn<'_>>,
    ) -> usize {
        clear_usage_anchor();
        let mut current = Rejected::new();
        for m in messages.iter() {
            for key in CARRIERS {
                current.extend(
                    m[key]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(fingerprint),
                );
            }
        }
        if current.is_empty() {
            return messages
                .iter_mut()
                .map(|m| strip_rejected_thinking(m, None))
                .sum();
        }
        self.rejected.extend(current);
        if let Some(write) = patch.filter(|_| !self.session_id.is_empty()) {
            write(&self.session_id, json!({(MODEL_CONFIG_KEY):self.rejected}));
        }
        messages
            .iter_mut()
            .map(|m| strip_rejected_thinking(m, Some(&self.rejected)))
            .sum()
    }
}

crate::native::inputs::fields! {
    Message {
        role,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Block {
        thinking,
        type_field ["type"],
    }
}

crate::native::inputs::required! {
    Block {
        thinking,
        type_field ["type"],
    }
}

crate::native::inputs::checks! {
    Block {
        type_is_thinking ["type"] eq => "thinking",
    }
}
