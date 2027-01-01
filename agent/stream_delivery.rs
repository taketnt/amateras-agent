//! Stream ownership and projection. Scrubbing and surface delivery are explicit host functions.
use serde_json::{json, Value};
use std::collections::HashSet;

pub const ECHOED_FRAMES: [&str; 2] = [
    "[CONTEXT COMPACTION — REFERENCE ONLY]",
    "[PRIOR CONTEXT — for reference only; not a new message]",
];
pub const COMMENTARY_WITHHELD: &str = "commentary_withheld";

#[derive(Default)]
pub struct HandoffStreamHold {
    held: String,
    passing: bool,
}
impl HandoffStreamHold {
    pub fn reset(&mut self) {
        self.held.clear();
        self.passing = false;
    }
    pub fn feed(&mut self, text: &str) -> String {
        if self.passing {
            return text.into();
        }
        self.held.push_str(text);
        let head = self.held.trim_start();
        if head.is_empty()
            || ECHOED_FRAMES
                .iter()
                .any(|f| f.starts_with(head) || head.starts_with(*f))
        {
            String::new()
        } else {
            self.release()
        }
    }
    pub fn release(&mut self) -> String {
        self.passing = true;
        std::mem::take(&mut self.held)
    }
}

fn parts(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn content(row: &Value) -> String {
    let c = &row["content"];
    if let Some(text) = c.as_str() {
        return text.into();
    }
    parts(c)
        .iter()
        .filter_map(|p| p.as_str().or_else(|| p["text"].as_str()))
        .collect::<Vec<_>>()
        .join("\n")
}
fn commentary(row: &Value) -> Vec<String> {
    parts(&row["codex_message_items"])
        .iter()
        .filter(|item| {
            item["type"] == "message"
                && item["phase"]
                    .as_str()
                    .is_some_and(|s| s.trim().eq_ignore_ascii_case("commentary"))
        })
        .map(|item| {
            parts(&item["content"])
                .iter()
                .filter(|p| p["type"] == "output_text")
                .filter_map(|p| p["text"].as_str())
                .collect::<String>()
                .trim()
                .to_owned()
        })
        .filter(|s| !s.is_empty())
        .collect()
}

pub fn withhold_held_row(
    row: &mut Value,
    hold: bool,
    show_commentary: bool,
    strip: impl Fn(&str) -> String,
) {
    if !hold || !row.is_object() {
        return;
    }
    let owned =
        row["display_kind"] == "hidden" && row["display_metadata"]["pending_silence_turn"] == true;
    if !owned && row["display_kind"].as_str().is_some_and(|k| !k.is_empty()) {
        return;
    }
    if !strip(&content(row)).trim().is_empty()
        || show_commentary && commentary(row).iter().any(|t| !strip(t).trim().is_empty())
    {
        row["display_kind"] = json!("hidden");
        if owned {
            if let Some(m) = row["display_metadata"].as_object_mut() {
                m.remove("pending_silence_turn");
                m.remove("silence_admission_id");
            }
        }
    }
}

pub fn publish_held_final_row(row: &mut Value, hold: bool, response: &str, joined: bool) {
    if !hold || !row.is_object() {
        return;
    }
    if row["display_kind"] == "hidden" {
        if let Some(m) = row.as_object_mut() {
            m.remove("display_kind");
        }
    }
    if !commentary(row).is_empty() {
        if !row["display_metadata"].is_object() {
            row["display_metadata"] = json!({});
        }
        row["display_metadata"][COMMENTARY_WITHHELD] = json!(true);
    }
    if joined && !content(row).is_empty() && row["content"] != response {
        if row.get("api_content").is_none() {
            row["api_content"] = row["content"].clone();
        }
        row["content"] = json!(response);
    }
}

pub fn normalize_interim_visible_text(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[derive(Default)]
pub struct StreamDelivery {
    generation: u64,
    pub dropped: u64,
    pub hold_stream: bool,
    pub hold_silence_reply: bool,
    pub needs_break: bool,
    handoff: HandoffStreamHold,
    streamed: String,
    delivered: HashSet<String>,
}

impl StreamDelivery {
    pub fn claim_stream_writer(&mut self) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        self.handoff.reset();
        self.generation
    }
    pub fn stream_writer_is_current(&self, token: u64) -> bool {
        self.generation == token
    }
    fn accept(&mut self, token: u64) -> bool {
        if self.stream_writer_is_current(token) {
            return true;
        }
        self.dropped = self.dropped.saturating_add(1);
        false
    }
    pub fn reset_stream_delivery_tracking(&mut self) {
        self.handoff.reset();
        self.streamed.clear();
    }
    pub fn current_streamed_assistant_text(&self) -> &str {
        &self.streamed
    }
    pub fn interim_content_was_streamed(&self, visible: &str) -> bool {
        let partial = normalize_interim_visible_text(&self.streamed);
        !partial.is_empty() && normalize_interim_visible_text(visible).starts_with(&partial)
    }
    pub fn interim_content_fully_streamed(&self, visible: &str) -> bool {
        let full = normalize_interim_visible_text(visible);
        !full.is_empty() && full == normalize_interim_visible_text(&self.streamed)
    }

    fn deliver(&mut self, text: &str, mut send: impl FnMut(&str) -> bool) -> bool {
        if text.is_empty() || self.hold_stream || self.hold_silence_reply || !send(text) {
            return false;
        }
        self.streamed.push_str(text);
        true
    }

    /// The host removes private reasoning and recalled context with a stateful scrubber.
    pub fn fire_stream_delta(
        &mut self,
        token: u64,
        delta: &str,
        scrub: impl FnOnce(&str) -> String,
        send: impl FnMut(&str) -> bool,
    ) -> bool {
        if !self.accept(token) {
            return false;
        }
        let add_break = self.needs_break && !delta.trim().is_empty();
        let visible = if add_break {
            self.needs_break = false;
            scrub(&format!("\n\n{delta}"))
        } else {
            scrub(delta)
        };
        let text = self.handoff.feed(&visible);
        let text = if !add_break && self.streamed.is_empty() {
            text.trim_start_matches('\n')
        } else {
            &text
        };
        self.deliver(text, send)
    }

    pub fn settle_handoff_hold(
        &mut self,
        token: u64,
        deliver: bool,
        send: impl FnMut(&str) -> bool,
    ) -> bool {
        if !self.accept(token) {
            return false;
        }
        let text = self.handoff.release();
        if !deliver {
            self.streamed.clear();
            return false;
        }
        let text = if self.streamed.is_empty() {
            text.trim_start_matches('\n')
        } else {
            &text
        };
        self.deliver(text, send)
    }

    /// Pass a projection that strips hidden text, fences recalled memory and redacts secrets.
    /// The send callback returns true only on confirmed delivery.
    pub fn emit_interim_assistant_message(
        &mut self,
        token: u64,
        row: &Value,
        show_commentary: bool,
        clarify_fallback: bool,
        project: impl Fn(&str) -> String,
        send: impl FnOnce(&str, bool) -> bool,
    ) -> bool {
        if !self.accept(token) || self.hold_stream {
            return false;
        }
        let asks = parts(&row["tool_calls"])
            .iter()
            .any(|t| t["function"]["name"] == "clarify");
        if self.hold_silence_reply && !asks {
            return false;
        }
        let mut raw = if show_commentary {
            commentary(row)
        } else {
            vec![]
        };
        if raw.is_empty() || asks && clarify_fallback {
            let body = project(&content(row));
            if raw.is_empty() || !body.trim().is_empty() {
                raw.clear();
                let key = normalize_interim_visible_text(&body);
                if key.is_empty() || key == "(empty)" || self.delivered.contains(&key) {
                    return false;
                }
                if send(&body, self.interim_content_fully_streamed(&body)) {
                    self.delivered.insert(key);
                    return true;
                }
                return false;
            }
        }
        let mut seen = HashSet::new();
        let pending: Vec<_> = raw
            .iter()
            .map(|t| project(t))
            .filter(|v| {
                let key = normalize_interim_visible_text(v);
                !key.is_empty()
                    && key != "(empty)"
                    && !self.delivered.contains(&key)
                    && seen.insert(key)
            })
            .collect();
        let visible = pending.join("\n\n");
        if visible.is_empty()
            || self
                .delivered
                .contains(&normalize_interim_visible_text(&visible))
        {
            return false;
        }
        if !send(&visible, self.interim_content_fully_streamed(&visible)) {
            return false;
        }
        self.delivered.extend(seen);
        true
    }
}

crate::native::inputs::fields! {
    Metadata {
        pending_silence_turn,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Item {
        content,
        phase,
        type_field ["type"],
    }
    Part {
        text,
        type_field ["type"],
    }
}

crate::native::inputs::required! {
    FinalMsg {
        content,
    }
    Part {
        text,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    AssistantMsg {
        codex_message_items,
        content,
        display_kind,
        display_metadata || {},
        tool_calls,
    }
    FinalMsg {
        content,
        display_kind,
        display_metadata || {},
    }
    Tc {
        function || {},
    }
}

crate::native::inputs::edits! {
    Metadata {
        pop_pending_silence_turn remove ["pending_silence_turn"] => null,
        pop_silence_admission_id remove ["silence_admission_id"] => null,
    }
}

crate::native::inputs::assign! {
    AssistantMsg {
        set_display_kind ["display_kind"] => "hidden",
    }
    FinalMsg {
        set_content ["content"],
        set_display_metadata ["display_metadata"],
    }
}

crate::native::inputs::checks! {
    AssistantMsg {
        display_kind_is_hidden ["display_kind"] eq => "hidden",
        has_display_kind ["display_kind"] truthy,
    }
    FinalMsg {
        display_kind_is_hidden ["display_kind"] eq => "hidden",
    }
    Item {
        type_is_not_message ["type"] ne => "message",
    }
    Part {
        type_is_output_text ["type"] eq => "output_text",
    }
}
