//! Delta frames in the replay ring: one entry per open text block or tool tail,
//! not one per token. Replay yields a single catch-up delta per run.

use serde_json::{json, Value};

/// Tool output runs split into a new entry once another chunk would exceed this size.
pub const TOOL_TAIL_BYTES: usize = 4096;
/// Retained cost of a chunk beyond its text, counted against the ring's byte caps.
pub const CHUNK_OVERHEAD_BYTES: usize = 128;
const TERMINAL_OUTPUT: &str = "agent.terminal.output";

/// Payload field holding the appended text. `thinking.delta` is absent on purpose:
/// its frames replace a status line.
fn text_field(event: &str) -> Option<&'static str> {
    match event {
        "message.delta" | "reasoning.delta" => Some("text"),
        TERMINAL_OUTPUT => Some("chunk"),
        _ => None,
    }
}

struct Delta<'a> {
    event: &'a str,
    field: &'static str,
    payload: &'a serde_json::Map<String, Value>,
    text: &'a str,
}

fn delta(params: &Value) -> Option<Delta<'_>> {
    let event = params.get("type")?.as_str()?;
    let field = text_field(event)?;
    let payload = params.get("payload")?.as_object()?;
    let text = payload.get(field)?.as_str()?;
    Some(Delta {
        event,
        field,
        payload,
        text,
    })
}

fn offset_of(payload: &serde_json::Map<String, Value>) -> Option<i64> {
    payload.get("offset").and_then(Value::as_i64)
}

/// Block identity of a delta frame (consecutive frames with one key form a run).
pub fn delta_key(params: &Value) -> Option<String> {
    let frame = delta(params)?;
    let block: serde_json::Map<_, _> = frame
        .payload
        .iter()
        .filter(|(k, _)| !matches!(k.as_str(), "rendered" | "offset") && k.as_str() != frame.field)
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let envelope: serde_json::Map<_, _> = params
        .as_object()?
        .iter()
        .filter(|(k, _)| !matches!(k.as_str(), "payload" | "seq"))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    // serde_json keeps object keys sorted, so equal blocks give equal keys.
    Some(json!([envelope, block]).to_string())
}

/// Length of the JSON-encoded string body, without quotes.
fn json_len(text: &str) -> usize {
    Value::from(text).to_string().len() - 2
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    pub seq: u64,
    pub text: String,
    pub rendered: Option<String>,
    pub offset: Option<i64>,
}

/// One open block's chunks, in sequence order.
#[derive(Debug, Clone)]
pub struct DeltaRun {
    pub key: String,
    pub chunks: Vec<Chunk>,
    pub size: usize,
    pub tail_bytes: usize,
    base_wire: usize,
    wire_prefix: Vec<usize>,
    has_rendered: bool,
    has_offset: bool,
    /// Where the next chunk must start, in UTF-16 units; `None` if unnumbered.
    next_offset: Option<i64>,
}

impl DeltaRun {
    pub fn start(key: String, event: &str) -> Self {
        let size = key.len();
        // Envelope keys added by `catch_up`.
        let base_wire = size + text_field(event).unwrap_or("text").len() + 32;
        Self {
            key,
            chunks: Vec::new(),
            size,
            tail_bytes: 0,
            base_wire,
            wire_prefix: vec![0],
            has_rendered: false,
            has_offset: false,
            next_offset: None,
        }
    }

    fn first_unseen(&self, last_seen: u64) -> usize {
        self.chunks.partition_point(|c| c.seq <= last_seen)
    }

    /// Compact JSON bytes of the catch-up frame for chunks after `last_seen`.
    pub fn unseen_wire_bytes(&self, last_seen: u64) -> usize {
        let index = self.first_unseen(last_seen);
        if index >= self.chunks.len() {
            return 0;
        }
        self.base_wire + self.wire_prefix[self.chunks.len()] - self.wire_prefix[index]
    }

    pub fn wire_bytes(&self) -> usize {
        self.unseen_wire_bytes(0)
    }

    /// A repeated offset stays its own frame so clients can drop it; a terminal
    /// run splits once it would exceed [`TOOL_TAIL_BYTES`].
    pub fn continues(&self, params: &Value) -> bool {
        delta(params).is_some_and(|frame| {
            offset_of(frame.payload) == self.next_offset
                && (frame.event != TERMINAL_OUTPUT
                    || self.tail_bytes + frame.text.len() <= TOOL_TAIL_BYTES)
        })
    }

    /// Appends one chunk and returns the growth in retained bytes. A frame that is
    /// not a delta is ignored.
    pub fn add(&mut self, seq: u64, params: &Value) -> usize {
        let Some(frame) = delta(params) else { return 0 };
        let rendered = frame.payload.get("rendered").and_then(Value::as_str);
        let offset = offset_of(frame.payload);
        self.next_offset =
            offset.map(|o| o.saturating_add(frame.text.encode_utf16().count() as i64));
        let grown = CHUNK_OVERHEAD_BYTES + frame.text.len() + rendered.map_or(0, str::len);
        self.size += grown;
        self.tail_bytes += frame.text.len();
        if rendered.is_some() && !self.has_rendered {
            self.base_wire += 14; // ,"rendered":""
            self.has_rendered = true;
        }
        if offset.is_some() && !self.has_offset {
            self.base_wire += 16; // ,"offset":<digits>
            self.has_offset = true;
        }
        let wire = json_len(frame.text) + rendered.map_or(0, json_len);
        self.wire_prefix
            .push(self.wire_prefix[self.wire_prefix.len() - 1] + wire);
        self.chunks.push(Chunk {
            seq,
            text: frame.text.to_owned(),
            rendered: rendered.map(str::to_owned),
            offset,
        });
        grown
    }

    /// The block key and its chunks newer than `last_seen`.
    pub fn unseen(&self, last_seen: u64) -> (&str, &[Chunk]) {
        (&self.key, &self.chunks[self.first_unseen(last_seen)..])
    }
}

/// The one delta carrying every chunk in `fresh`, as `(seq, params)`.
pub fn catch_up(key: &str, fresh: &[Chunk]) -> Option<(u64, Value)> {
    let (first, last) = (fresh.first()?, fresh.last()?);
    let (mut params, mut payload): (Value, serde_json::Map<String, Value>) =
        serde_json::from_str(key).ok()?;
    let field = text_field(params.get("type")?.as_str()?)?;
    let text: String = fresh.iter().map(|c| c.text.as_str()).collect();
    payload.insert(field.into(), text.into());
    let rendered: Option<String> = fresh.iter().map(|c| c.rendered.as_deref()).collect();
    if let Some(rendered) = rendered {
        payload.insert("rendered".into(), rendered.into());
    }
    if let Some(offset) = first.offset {
        payload.insert("offset".into(), offset.into());
    }
    params
        .as_object_mut()?
        .insert("payload".into(), payload.into());
    Some((last.seq, params))
}
