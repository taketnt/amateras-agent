use serde_json::Value;
use std::collections::VecDeque;
pub const MAX_FRAME: usize = 8 << 20;
pub struct Outbox {
    frames: VecDeque<String>,
    bytes: usize,
    limit: usize,
    closed: bool,
}
impl Outbox {
    pub fn new(limit: usize) -> Self {
        Self {
            frames: VecDeque::new(),
            bytes: 0,
            limit,
            closed: false,
        }
    }
    pub fn enqueue(&mut self, value: &Value) -> bool {
        if self.closed {
            return false;
        }
        let frame = value.to_string();
        if frame.len() > MAX_FRAME
            || frame.len() > self.limit.saturating_sub(self.bytes)
            || self.frames.len() >= 16384
        {
            self.close();
            return false;
        }
        self.bytes += frame.len();
        self.frames.push_back(frame);
        true
    }
    pub fn take(&mut self) -> Option<String> {
        let frame = self.frames.pop_front()?;
        self.bytes -= frame.len();
        Some(frame)
    }
    pub fn close(&mut self) {
        self.closed = true;
        self.frames.clear();
        self.bytes = 0
    }
    pub fn closed(&self) -> bool {
        self.closed
    }
}
