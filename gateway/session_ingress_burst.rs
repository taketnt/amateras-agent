//! Busy-input debounce, driven by the adapter's monotonic clock. The host
//! commits a returned batch before acknowledging its absorbed arrivals.
use serde_json::{json, Value};
use std::collections::{BTreeMap, VecDeque};
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Photo,
    Text,
    Immediate,
}
pub fn kind(event: &Value, debounce_candidate: bool) -> Kind {
    if event["message_type"] == "photo" && event["internal"] != true {
        Kind::Photo
    } else if debounce_candidate {
        Kind::Text
    } else {
        Kind::Immediate
    }
}
#[derive(Clone, Debug)]
pub struct Burst {
    pub head: Value,
    pub absorbed: Vec<Value>,
    pub kind: Kind,
    pub first_ts: f64,
    pub last_ts: f64,
    pub ticket: u64,
}
pub struct BurstGate {
    debounce: f64,
    hard_cap: f64,
    next: u64,
    held: BTreeMap<String, Burst>,
    queued: BTreeMap<String, VecDeque<Burst>>,
    writing: BTreeMap<String, u64>,
    persist: Option<u64>,
}
impl BurstGate {
    pub fn new(debounce: f64, hard_cap: f64) -> Result<Self, &'static str> {
        if [debounce, hard_cap]
            .iter()
            .any(|s| !s.is_finite() || *s < 0.)
        {
            return Err("invalid debounce window");
        }
        Ok(Self {
            debounce,
            hard_cap,
            next: 0,
            held: BTreeMap::new(),
            queued: BTreeMap::new(),
            writing: BTreeMap::new(),
            persist: None,
        })
    }
    pub fn holds_busy_burst(&self, key: &str) -> bool {
        self.held.contains_key(key)
            || self.queued.contains_key(key)
            || self.writing.contains_key(key)
    }
    pub fn deadline(&self, key: &str) -> Option<f64> {
        self.held
            .get(key)
            .map(|b| (b.last_ts + self.debounce).min(b.first_ts + self.hard_cap))
    }
    pub fn flush(&mut self, key: &str) {
        if let Some(batch) = self.held.remove(key) {
            self.queued.entry(key.into()).or_default().push_back(batch)
        }
    }
    pub fn flush_due(&mut self, now: f64) {
        let keys: Vec<_> = self
            .held
            .keys()
            .filter(|k| self.deadline(k).is_some_and(|t| t <= now))
            .cloned()
            .collect();
        for key in keys {
            self.flush(&key)
        }
    }
    pub fn serial_command_barrier(&mut self) -> bool {
        for key in self.held.keys().cloned().collect::<Vec<_>>() {
            self.flush(&key)
        }
        self.queued.is_empty() && self.writing.is_empty()
    }
    pub fn dispatch_busy_burst(
        &mut self,
        key: &str,
        event: Value,
        kind: Kind,
        now: f64,
        merge: impl FnOnce(&Value, &Value, Kind) -> Option<Value>,
    ) -> Result<u64, &'static str> {
        if key.is_empty() || !now.is_finite() || !event.is_object() {
            return Err("invalid arrival");
        }
        self.flush_due(now);
        if let Some(b) = self.held.get_mut(key) {
            if now < b.last_ts {
                return Err("nonmonotonic arrival");
            }
            if b.kind == kind
                && kind != Kind::Immediate
                && b.head.get("_burst_stop_epoch").is_none()
            {
                if let Some(head) = merge(&b.head, &event, kind).filter(Value::is_object) {
                    b.head = head;
                    b.absorbed.push(event);
                    b.last_ts = now;
                    return Ok(b.ticket);
                }
            }
        }
        self.flush(key);
        self.next = self.next.checked_add(1).ok_or("ticket overflow")?;
        self.held.insert(
            key.into(),
            Burst {
                head: event,
                absorbed: vec![],
                kind,
                first_ts: now,
                last_ts: now,
                ticket: self.next,
            },
        );
        if kind == Kind::Immediate || self.debounce == 0.0 || self.hard_cap == 0.0 {
            self.flush(key)
        }
        Ok(self.next)
    }
    pub fn take_for_commit(&mut self, key: &str) -> Option<Burst> {
        if self.writing.contains_key(key) {
            return None;
        }
        let queue = self.queued.get_mut(key)?;
        let batch = queue.pop_front()?;
        if queue.is_empty() {
            self.queued.remove(key);
        }
        self.writing.insert(key.into(), batch.ticket);
        Some(batch)
    }
    pub fn settle(&mut self, key: &str, ticket: u64) -> bool {
        if self.writing.get(key) != Some(&ticket) {
            return false;
        }
        self.writing.remove(key);
        true
    }
    pub fn fence_held_burst(&mut self, key: &str, epoch: u64) {
        if let Some(b) = self.held.get_mut(key) {
            b.head["_burst_stop_epoch"] = json!(epoch)
        }
    }
    pub fn discard_busy_burst(&mut self, key: &str) -> Option<Burst> {
        self.held.remove(key)
    }
    pub fn when_returned_inputs_durable(&mut self, latest: u64) {
        self.persist = Some(latest)
    }
    pub fn take_persist(&mut self, other_input_pending: bool) -> Option<u64> {
        if other_input_pending
            || !self.held.is_empty()
            || !self.queued.is_empty()
            || !self.writing.is_empty()
        {
            return None;
        }
        self.persist.take()
    }
}
