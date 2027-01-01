//! Distinct-message accounting across a turn, including split messages.
use serde_json::Value;
use std::collections::HashSet;
#[derive(Default)]
pub struct StreamCeiling {
    ids: HashSet<String>,
    unknown: usize,
    pub cap: Option<usize>,
    pub handoff_failed: bool,
}
impl StreamCeiling {
    pub fn opened(&self) -> usize {
        self.ids.len().saturating_add(self.unknown)
    }
    pub fn note_unknown(&mut self) {
        self.unknown = self.unknown.saturating_add(1);
    }
    pub fn observe(&mut self, result: &Value) {
        if result["success"] != true {
            return;
        }
        self.observe_delivered(result);
    }

    /// Called on failure only after the adapter confirmed an exact prefix.
    pub(super) fn observe_delivered(&mut self, result: &Value) {
        let mut identified = false;
        for id in std::iter::once(&result["message_id"])
            .chain(std::iter::once(&result["raw_response"]["last_message_id"]))
            .chain(
                result["raw_response"]["delivered_message_ids"]
                    .as_array()
                    .into_iter()
                    .flatten(),
            )
            .chain(
                result["continuation_message_ids"]
                    .as_array()
                    .into_iter()
                    .flatten(),
            )
            .chain(
                result["raw_response"]["message_ids"]
                    .as_array()
                    .into_iter()
                    .flatten(),
            )
        {
            let id = match id {
                Value::String(s) if !s.trim().is_empty() && s != "__no_edit__" => s.clone(),
                Value::Number(n) if n.as_u64() != Some(0) => n.to_string(),
                _ => continue,
            };
            identified = true;
            self.ids.insert(id);
        }
        if !identified {
            self.note_unknown();
        }
    }
    pub fn need(&self, chunks: &[String], count: impl Fn(&str) -> usize) -> usize {
        chunks
            .iter()
            .filter(|s| !s.is_empty())
            .fold(0usize, |sum, s| sum.saturating_add(count(s).max(1)))
    }
    pub fn exceeds(&self, need: usize, editing: bool) -> bool {
        !self.handoff_failed
            && self.cap.is_some_and(|cap| {
                self.opened()
                    .saturating_add(need.saturating_sub(usize::from(editing)))
                    > cap
            })
    }
    pub fn seal_cut(&self, head: usize, remaining: usize, finalize: bool) -> bool {
        self.exceeds(
            head.saturating_sub(1)
                .saturating_add(if finalize { remaining } else { 1 }),
            false,
        )
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Raw {
        message_ids,
    }
}
