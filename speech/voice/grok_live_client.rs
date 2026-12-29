//! Local playout and event bookkeeping. Completed calls are returned for review.
use serde_json::Value;
use std::collections::{BTreeSet, VecDeque};
#[derive(Default)]
pub struct HeardLedger {
    items: Vec<HeardItem>,
    play_head: f64,
}
pub struct HeardItem {
    pub item_id: String,
    pub content_index: usize,
    chunks: Vec<(f64, f64)>,
    queued: usize,
}
impl HeardItem {
    pub fn end(&self) -> f64 {
        self.chunks.last().map_or(0.0, |(at, d)| at + d)
    }
    pub fn unfinished(&self, now: f64) -> bool {
        self.queued > 0 || now < self.end()
    }
    pub fn heard_ms(&self, now: f64) -> u64 {
        let seconds = self
            .chunks
            .iter()
            .map(|(at, len)| (now - at).clamp(0.0, *len))
            .sum::<f64>();
        (seconds * 1000.0).round_ties_even() as u64
    }
}
impl HeardLedger {
    pub fn queued(&mut self, id: &str, index: usize, now: f64) {
        if id.is_empty() || !now.is_finite() {
            return;
        }
        let count = self.items.len();
        let mut i = 0;
        self.items.retain(|item| {
            i += 1;
            item.unfinished(now) || i == count && item.item_id == id
        });
        if self.items.last().is_none_or(|v| v.item_id != id) {
            self.items.push(HeardItem {
                item_id: id.into(),
                content_index: index,
                chunks: vec![],
                queued: 0,
            });
        }
        if let Some(t) = self.items.last_mut() {
            t.queued = t.queued.saturating_add(1);
        }
    }
    pub fn played(&mut self, id: &str, seconds: f64, now: f64) {
        if !seconds.is_finite() || seconds < 0.0 || !now.is_finite() {
            return;
        }
        let at = now.max(self.play_head);
        self.play_head = at + seconds;
        if let Some(item) = self.items.iter_mut().rev().find(|v| v.item_id == id) {
            if item.queued > 0 {
                item.queued -= 1;
                item.chunks.push((at, seconds));
            }
        }
    }
    pub fn cut(&mut self, now: f64) -> Vec<HeardItem> {
        self.play_head = 0.0;
        std::mem::take(&mut self.items)
            .into_iter()
            .filter(|item| item.unfinished(now))
            .collect()
    }
}
#[derive(Default)]
pub struct CompletedToolCalls {
    pending: Vec<(Value, String)>,
    settled: BTreeSet<String>,
    finished: VecDeque<(String, String)>,
}
fn call_id(call: &Value) -> Option<&str> {
    call["call_id"].as_str().filter(|s| !s.trim().is_empty())
}
impl CompletedToolCalls {
    pub fn reset(&mut self) {
        self.pending.clear();
        self.finished.clear();
    }
    fn settle(&mut self, call: &Value, status: &str) -> Option<Value> {
        let id = call_id(call)?;
        if !self.settled.insert(id.to_owned()) {
            return None;
        }
        let old = self
            .pending
            .iter()
            .position(|(v, _)| call_id(v) == Some(id))
            .map(|i| self.pending.remove(i).0);
        if status != "completed" {
            return None;
        }
        let mut merged = old.unwrap_or_else(|| serde_json::json!({}));
        merged.as_object_mut()?.extend(call.as_object()?.clone());
        Some(merged)
    }
    pub fn arguments_done(&mut self, call: &Value, response_id: &str) -> Option<Value> {
        let id = call_id(call)?;
        if self.settled.contains(id) {
            return None;
        }
        if let Some((_, status)) = self
            .finished
            .iter()
            .find(|(key, _)| key == response_id)
            .cloned()
        {
            return self.settle(call, &status);
        }
        if let Some(row) = self
            .pending
            .iter_mut()
            .find(|(v, _)| call_id(v) == Some(id))
        {
            *row = (call.clone(), response_id.into());
        } else {
            self.pending.push((call.clone(), response_id.into()));
        }
        None
    }
    pub fn item_done(&mut self, item: &Value) -> Option<Value> {
        if item["type"] != "function_call" {
            return None;
        }
        self.settle(item, item["status"].as_str().unwrap_or_default())
    }
    pub fn response_done(&mut self, id: &str, status: &str, output: &Value) -> Vec<Value> {
        if !id.is_empty() {
            if let Some(row) = self.finished.iter_mut().find(|(key, _)| key == id) {
                row.1 = status.to_owned();
            } else {
                self.finished.push_back((id.into(), status.into()));
                if self.finished.len() > 64 {
                    self.finished.pop_front();
                }
            }
        }
        let mut complete = vec![];
        for item in output
            .as_array()
            .into_iter()
            .flatten()
            .filter(|item| item["type"] == "function_call")
        {
            if let Some(call) = self.settle(
                item,
                item["status"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(status),
            ) {
                complete.push(call);
            }
        }
        let pending: Vec<_> = self
            .pending
            .iter()
            .filter(|(_, owner)| owner.is_empty() || owner == id)
            .map(|p| p.0.clone())
            .collect();
        for item in pending {
            if let Some(call) = self.settle(&item, status) {
                complete.push(call);
            }
        }
        complete
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn interruption_keeps_heard_length_and_discards_duplicate_calls() {
        let mut ledger = HeardLedger::default();
        ledger.queued("a", 0, 0.0);
        ledger.played("a", 1.0, 0.0);
        assert_eq!(ledger.cut(0.25)[0].heard_ms(0.25), 250);
        let mut calls = CompletedToolCalls::default();
        let event = json!({"call_id":"c","arguments":"{}"});
        assert!(calls.arguments_done(&event, "r").is_none());
        assert!(calls
            .response_done("r", "cancelled", &Value::Null)
            .is_empty());
        assert!(calls.arguments_done(&event, "r").is_none());
        let done = json!({"type":"function_call","status":"completed","call_id":"b"});
        assert!(calls.item_done(&done).is_some());
        assert!(calls.item_done(&done).is_none());
    }
}
