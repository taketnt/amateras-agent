//! Per-authority producer hooks. Successful observed turns stay open until delivery.
use crate::persistence::authority::admissions::{AdmissionRecord, AdmissionStatus};
use serde_json::Value;
use std::collections::BTreeMap;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Success,
    Failure,
    Cancelled,
}
pub trait Hooks {
    type Error: From<&'static str>;
    fn open(&mut self, id: &str, event: &Value) -> Result<(), Self::Error>;
    fn stop_typing(&mut self, id: &str);
    fn complete(&mut self, id: &str, outcome: Outcome);
}
#[derive(Default)]
struct Bracket {
    observed: bool,
    open: bool,
    typing: bool,
}
#[derive(Default)]
pub struct ProducerTurns {
    turns: BTreeMap<String, Bracket>,
}
pub fn executed_outcome(captured: &Value) -> Outcome {
    let r = captured
        .get("terminal_result")
        .unwrap_or(&captured["result"]);
    if r["interrupted"] == true {
        Outcome::Cancelled
    } else if r["failed"] == true
        || r["error"].as_str().is_some_and(|s| !s.is_empty())
        || r["error"].is_object()
    {
        Outcome::Failure
    } else {
        Outcome::Success
    }
}
impl ProducerTurns {
    pub fn mark_producer_admission(&mut self, event: &Value, row: &AdmissionRecord) {
        if event["_producer_delivery"] == true && row.status == AdmissionStatus::Queued {
            self.turns
                .entry(row.admission_id.clone())
                .or_default()
                .observed |= event["_busy_observed"] == true;
        }
    }
    pub fn producer_turn<H: Hooks>(
        &mut self,
        h: &mut H,
        id: &str,
        event: &Value,
        run: impl FnOnce() -> Result<Value, H::Error>,
    ) -> Result<Value, H::Error> {
        let Some(b) = self.turns.get_mut(id) else {
            return run();
        };
        if b.open {
            return Err("producer_already_running".into());
        }
        if let Err(e) = h.open(id, event) {
            h.stop_typing(id);
            self.turns.remove(id);
            return Err(e);
        }
        b.open = true;
        b.typing = true;
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run));
        b.typing = false;
        h.stop_typing(id);
        let outcome = match &result {
            Ok(Ok(v)) => executed_outcome(v),
            _ => Outcome::Failure,
        };
        if outcome != Outcome::Success {
            self.close_producer_turn(h, id, outcome);
        }
        match result {
            Ok(v) => v,
            Err(p) => std::panic::resume_unwind(p),
        }
    }
    pub fn close_producer_turn(&mut self, h: &mut impl Hooks, id: &str, outcome: Outcome) {
        if let Some(b) = self.turns.remove(id) {
            if b.typing {
                h.stop_typing(id)
            }
            if b.open {
                h.complete(id, outcome)
            }
        }
    }
    pub fn close_settled_turn(&mut self, h: &mut impl Hooks, id: &str) {
        if self.turns.get(id).is_some_and(|b| !b.observed) {
            self.close_producer_turn(h, id, Outcome::Success)
        }
    }
    pub fn close_observed_turn(&mut self, h: &mut impl Hooks, id: &str, delivered: bool) {
        if let Some(b) = self.turns.get_mut(id) {
            if !b.observed {
                return;
            }
            b.observed = false;
            if b.open {
                self.close_producer_turn(
                    h,
                    id,
                    if delivered {
                        Outcome::Success
                    } else {
                        Outcome::Failure
                    },
                )
            }
        }
    }
    pub fn drop_producer_turn(&mut self, h: &mut impl Hooks, id: &str) {
        self.close_producer_turn(h, id, Outcome::Failure)
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        error,
        failed,
        interrupted,
    }
}

crate::native::inputs::required! {
    Row {
        admission_id,
        status,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Result {
        failed_or_error ["failed", "error"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Captured {
        result,
    }
}

crate::native::inputs::checks! {
    Result {
        has_error ["error"] truthy,
        has_failed ["failed"] truthy,
        has_interrupted ["interrupted"] truthy,
    }
}
