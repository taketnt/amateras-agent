//! Single coordinator for concurrently produced outcomes. Progress commits
//! can be durable ahead of the transcript, but publication always follows call order.
use serde_json::Value;
use std::collections::BTreeMap;

/// Host-prepared result. The row has already been budgeted, redacted and wrapped.
pub struct Slot {
    pub row: Value,
    pub display: Value,
    pub facts: Value,
    pub duration: f64,
    pub observation: Option<Value>,
    pub subdir_hints: String,
    pub notices: String,
    pub blocked: bool,
    pub risk: Option<Value>,
}
pub trait PublicationHost {
    /// Create an interrupted, timed-out, or refused result from the host's admission records.
    fn unfinished(&mut self, index: usize, refused: bool) -> Slot;
    fn tag_turn_row(&mut self, row: &mut Value, turn_token: &str);
    /// Flush the visible prefix and held rows atomically. Mark persisted rows in place.
    fn flush(&mut self, messages: &mut [Value], ahead: &mut [(usize, &mut Value)]) -> bool;
    /// Observe in call order. Return rebuilt content after spilling, hints and notices.
    fn observe(&mut self, index: usize, slot: &Slot) -> Result<Option<Value>, &'static str>;
    fn sync_rewritten(&mut self, row: &Value, before: &Value) -> bool;
    fn release_replaced(&mut self, row: &Value, before: &Value);
    fn emit_complete(&mut self, index: usize, display: &Value, risk: Option<&Value>, blocked: bool);
    fn abandon_gate(&mut self);
    fn print_console(&mut self, index: usize, duration: f64, display: &Value);
    fn restore_running_label(&mut self) {}
}

pub struct ConcurrentBatchLanding {
    turn_token: String,
    total: usize,
    next: usize,
    sealed: usize,
    ahead: BTreeMap<usize, Slot>,
    console: BTreeMap<usize, (f64, Value)>,
    failed: bool,
    finished: bool,
}
impl ConcurrentBatchLanding {
    pub fn new(total: usize, turn_token: String) -> Self {
        Self {
            turn_token,
            total,
            next: 0,
            sealed: 0,
            ahead: BTreeMap::new(),
            console: BTreeMap::new(),
            failed: false,
            finished: false,
        }
    }
    pub fn next_slot(&self) -> usize {
        self.next
    }
    pub fn failed(&self) -> bool {
        self.failed
    }
    fn refuse(&mut self, host: &mut impl PublicationHost) {
        if !self.failed {
            self.failed = true;
            host.abandon_gate();
        }
    }
    fn join(host: &mut impl PublicationHost, index: usize, slot: &mut Slot) -> bool {
        if slot.observation.is_none() {
            return true;
        }
        let content = match host.observe(index, slot) {
            Ok(Some(content)) => content,
            Ok(None) => return true,
            Err(_) => return false,
        };
        if slot.row["content"] == content {
            return true;
        }
        let before = std::mem::replace(&mut slot.row["content"], content);
        if slot.row["_db_persisted"] == true && !host.sync_rewritten(&slot.row, &before) {
            slot.row["content"] = before;
        } else {
            host.release_replaced(&slot.row, &before);
        }
        true
    }
    fn drain(&mut self, host: &mut impl PublicationHost, messages: &mut Vec<Value>) {
        while !self.failed && self.next < self.sealed {
            let Some(slot) = self.ahead.get_mut(&self.next) else {
                break;
            };
            if !Self::join(host, self.next, slot) {
                self.refuse(host);
                break;
            }
            if let Some(slot) = self.ahead.remove(&self.next) {
                messages.push(slot.row);
            }
            self.next += 1;
        }
    }
    fn commit(
        &mut self,
        host: &mut impl PublicationHost,
        messages: &mut Vec<Value>,
        index: usize,
        mut slot: Slot,
    ) {
        if index >= self.total || index < self.next || self.ahead.contains_key(&index) {
            return;
        }
        if slot.row.is_object() {
            host.tag_turn_row(&mut slot.row, &self.turn_token);
        }
        if slot.blocked && slot.row.is_object() {
            slot.row["effect_disposition"] = Value::String("none".into());
        }
        if self.failed || !slot.row.is_object() {
            self.ahead.insert(index, slot);
            self.refuse(host);
            return;
        }
        let ready = index < self.sealed && index == self.next;
        if ready && !Self::join(host, index, &mut slot) {
            self.ahead.insert(index, slot);
            self.refuse(host);
            return;
        }
        let display = slot.display.take();
        let duration = slot.duration;
        let blocked = slot.blocked;
        let risk = slot.risk.take();
        if ready {
            messages.push(slot.row);
            self.next += 1;
        } else {
            self.ahead.insert(index, slot);
        }
        let mut held: Vec<_> = self
            .ahead
            .iter_mut()
            .map(|(&i, s)| (i, &mut s.row))
            .collect();
        if !host.flush(messages, &mut held) {
            self.refuse(host);
            return;
        }
        if ready {
            self.drain(host, messages);
        }
        if self.failed {
            return;
        }
        host.emit_complete(index, &display, risk.as_ref(), blocked);
        self.console.insert(index, (duration, display));
    }
    /// The coordinator passes the same outcome slots on each poll. Consumed slots
    /// remain accounted for by the visible prefix or durable ahead map.
    pub fn on_progress(
        &mut self,
        host: &mut impl PublicationHost,
        messages: &mut Vec<Value>,
        admitted: &[bool],
        results: &mut [Option<Slot>],
    ) {
        self.segment_progress(host, messages, admitted, results, self.total)
    }

    /// Only siblings in the current segment share an admission barrier.
    /// Earlier results must be observed before the next segment starts.
    pub(super) fn segment_progress(
        &mut self,
        host: &mut impl PublicationHost,
        messages: &mut Vec<Value>,
        admitted: &[bool],
        results: &mut [Option<Slot>],
        end: usize,
    ) {
        if self.failed || self.finished {
            return;
        }
        if end > self.total || end < self.sealed || results.len() != self.total {
            self.refuse(host);
            return;
        }
        if self.sealed < end
            && (self.sealed..end).all(|i| {
                i < self.next
                    || self.ahead.contains_key(&i)
                    || admitted.get(i) == Some(&true)
                    || results[i].is_some()
            })
        {
            self.sealed = end;
            self.drain(host, messages);
        }
        for (i, outcome) in results.iter_mut().enumerate().take(end) {
            if self.failed {
                break;
            }
            if let Some(slot) = outcome.take() {
                self.commit(host, messages, i, slot);
            }
        }
        if !self.failed && self.next < self.total {
            host.restore_running_label();
        }
    }
    /// Call after admissions close. Preserve even failed writes in memory for the
    /// turn-end retry. Never repeat an observation or a console emission.
    pub fn finish(
        &mut self,
        host: &mut impl PublicationHost,
        messages: &mut Vec<Value>,
        results: &mut [Option<Slot>],
    ) -> bool {
        if self.finished {
            return !self.failed;
        }
        if results.len() != self.total {
            self.refuse(host);
        }
        self.sealed = self.total;
        self.drain(host, messages);
        for index in 0..self.total {
            if index < self.next || self.ahead.contains_key(&index) {
                continue;
            }
            let slot = results
                .get_mut(index)
                .and_then(Option::take)
                .unwrap_or_else(|| host.unfinished(index, self.failed));
            self.commit(host, messages, index, slot);
        }
        if self.failed {
            for (_, slot) in std::mem::take(&mut self.ahead) {
                messages.push(slot.row);
            }
            self.next = self.total;
        }
        for (index, (duration, display)) in std::mem::take(&mut self.console) {
            host.print_console(index, duration, &display);
        }
        self.finished = true;
        !self.failed
    }
    pub fn abandon(
        &mut self,
        host: &mut impl PublicationHost,
        messages: &mut Vec<Value>,
        results: &mut [Option<Slot>],
    ) {
        if !self.finished {
            self.refuse(host);
            self.finish(host, messages, results);
        }
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        content,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    ToolMessage {
        name,
    }
}

crate::native::inputs::required! {
    Rebuilt {
        content,
    }
}

crate::native::inputs::assign! {
    Row {
        set_content ["content"],
    }
}
