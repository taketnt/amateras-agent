use super::tool_dispatch_evidence::refuse_unrecorded_dispatch;
use crate::session_rules::turns::coalesce_tool_call_id;
use serde_json::Value;
use std::collections::HashSet;
/// Bound to one assistant request. A failed durable write closes the entire round.
pub struct Attempts {
    ids: HashSet<String>,
    closed: bool,
}
impl Attempts {
    pub fn new(calls: &[Value]) -> Self {
        Self {
            ids: calls
                .iter()
                .map(|c| coalesce_tool_call_id(c).to_owned())
                .collect(),
            closed: false,
        }
    }
    pub fn close(&mut self) {
        self.closed = true;
    }
    pub fn record(
        &mut self,
        id: &str,
        interrupted: impl Fn() -> bool,
        record: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), Value> {
        if self.closed || !self.ids.remove(id) {
            return Err(serde_json::json!({"executed":false,"error":"request no longer active"}));
        }
        let r = refuse_unrecorded_dispatch(id, interrupted, record);
        if r.is_err() {
            self.close()
        }
        r
    }
}

crate::native::inputs::fields! {
    Request {
        tool_calls,
    }
}
