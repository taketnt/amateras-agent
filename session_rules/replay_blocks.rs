//! Edit replayable assistant text while retaining provider-specific ordering.
use serde_json::{json, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sidecar {
    Anthropic,
    Bedrock,
}

impl Sidecar {
    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "anthropic_content_blocks" => Some(Self::Anthropic),
            "bedrock_content_blocks" => Some(Self::Bedrock),
            _ => None,
        }
    }
    fn text(self, b: &Value) -> bool {
        match self {
            Self::Anthropic => b["type"] == "text",
            Self::Bedrock => b.get("text").is_some(),
        }
    }
    fn tool(self, b: &Value) -> bool {
        match self {
            Self::Anthropic => b["type"] == "tool_use",
            Self::Bedrock => b.get("toolUse").is_some(),
        }
    }
    fn make(self, text: &str) -> Value {
        match self {
            Self::Anthropic => json!({"type":"text","text":text}),
            Self::Bedrock => json!({"text":text}),
        }
    }
    fn plain(self, b: &Value) -> bool {
        b["text"].is_string()
            && b.as_object()
                .is_some_and(|o| o.len() == if self == Self::Anthropic { 2 } else { 1 })
    }
}

pub fn resync_ordered_sidecar(blocks: &[Value], text: &str, spec: Sidecar) -> Vec<Value> {
    let mut kept = Vec::new();
    let mut slot = None;
    for b in blocks {
        if spec.text(b) {
            slot.get_or_insert(kept.len());
        } else {
            kept.push(b.clone());
        }
    }
    if !text.is_empty() {
        let idx = slot
            .or_else(|| kept.iter().position(|v| spec.tool(v)))
            .unwrap_or(kept.len());
        kept.insert(idx, spec.make(text));
    }
    kept
}
pub fn carry_into_ordered_sidecar(
    blocks: &[Value],
    prefix: &str,
    suffix: &str,
    spec: Sidecar,
) -> Vec<Value> {
    let Some(first) = blocks.iter().position(|b| spec.text(b)) else {
        return resync_ordered_sidecar(blocks, &format!("{prefix}{suffix}"), spec);
    };
    let last = blocks.iter().rposition(|b| spec.text(b)).unwrap();
    let mut out = blocks.to_vec();
    if !suffix.is_empty() {
        if spec.plain(&out[last]) {
            out[last] = spec.make(&format!("{}{suffix}", out[last]["text"].as_str().unwrap()))
        } else {
            out.insert(last + 1, spec.make(suffix))
        }
    }
    if !prefix.is_empty() {
        if spec.plain(&out[first]) {
            out[first] = spec.make(&format!("{prefix}{}", out[first]["text"].as_str().unwrap()))
        } else {
            out.insert(first, spec.make(prefix))
        }
    }
    out
}

pub fn carry_into_codex_items(items: &[Value], prefix: &str, suffix: &str) -> Option<Vec<Value>> {
    let mut carriers = items
        .iter()
        .enumerate()
        .filter(|(_, m)| m["type"] == "message" && m["role"] == "assistant")
        .flat_map(|(i, m)| {
            m["content"]
                .as_array()
                .into_iter()
                .flatten()
                .enumerate()
                .filter(|(_, p)| {
                    matches!(p["type"].as_str(), Some("text" | "output_text"))
                        && p["text"].is_string()
                })
                .map(move |(j, _)| (i, j))
        });
    let first = carriers.next()?;
    let last = carriers.last().unwrap_or(first);
    let mut out = items.to_vec();
    for ((i, j), extra, start) in [(first, prefix, true), (last, suffix, false)] {
        if extra.is_empty() {
            continue;
        }
        let text = &mut out[i]["content"][j]["text"];
        let old = text.as_str().unwrap();
        *text = Value::String(if start {
            format!("{extra}{old}")
        } else {
            format!("{old}{extra}")
        });
        out[i].as_object_mut()?.remove("id");
    }
    Some(out)
}

crate::native::inputs::fields! {
    @module result_inputs;
    Item {
        content || [],
        role,
        type_field ["type"],
    }
}

crate::native::inputs::checks! {
    Item {
        role_is_assistant ["role"] eq => "assistant",
        type_is_message ["type"] eq => "message",
    }
}
