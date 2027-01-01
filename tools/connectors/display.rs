use super::{contract::SettleReason, operation::ConnectionOperation};
use serde_json::{json, Value};
use std::collections::BTreeSet;
pub fn connected_slugs(items: &[Value]) -> BTreeSet<String> {
    items
        .iter()
        .filter(|v| v["connected"] == true)
        .filter_map(|v| v["connector"].as_str())
        .map(str::to_lowercase)
        .collect()
}
pub struct DisplayOperation {
    pub operation: ConnectionOperation,
    pub suggested: Vec<String>,
    before: BTreeSet<String>,
    said: Option<String>,
}
impl DisplayOperation {
    pub fn new(operation: ConnectionOperation, suggested: Vec<String>, before: &[Value]) -> Self {
        Self {
            operation,
            suggested,
            before: connected_slugs(before),
            said: None,
        }
    }
    pub fn request_payload(&self) -> Value {
        let mut v = self.operation.request_payload();
        v["display"] = json!({"suggested":self.suggested});
        v
    }
    pub fn apply_answer(&mut self, raw: &str, now: f64) -> Result<bool, &'static str> {
        if self.operation.settled() {
            return Ok(false);
        }
        if !now.is_finite() {
            return Err("invalid clock");
        }
        if self.operation.remaining_seconds(now) <= 0.0 {
            return Ok(self.operation.settle(SettleReason::Deadline, now));
        }
        let v: Value = serde_json::from_str(raw).map_err(|_| "invalid display response")?;
        if !v.is_object() {
            return Err("invalid display response");
        }
        self.said = v["said"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);
        Ok((self.said.is_some() || v["settled_by"] == "continue")
            && self.operation.settle(SettleReason::Continue, now))
    }
    pub fn result(&self, items: &[Value]) -> Value {
        let after = connected_slugs(items);
        let mut result = json!({"connected":after,"newly_connected":after.difference(&self.before).collect::<Vec<_>>(),"suggested":self.suggested});
        if let Some(s) = &self.said {
            result["said"] = json!(s);
        }
        if self.operation.settled_by() == Some(SettleReason::Deadline) {
            result["timed_out"] = json!(true);
        }
        result
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Answer {
        said || "",
        settled_by,
    }
}

crate::native::inputs::assign! {
    Result {
        set_said ["said"],
    }
}

crate::native::inputs::normalized! {
    Answer {
        said_strip ["said"] trim true true => "",
    }
}
