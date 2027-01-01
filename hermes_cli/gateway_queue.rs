//! Per-view projection of an owner's persistent prompt FIFO.
use super::gateway_client::{Failure, GatewayClient, Transport};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

pub const STARTED_REFUSALS: &[&str] = &["stale_generation", "admission_started"];
pub const OWN_QUEUE_HOLD_S: u64 = 2;

#[derive(Default)]
pub struct Queue {
    pub session: String,
    pub pending: Vec<Value>,
    pub adopted: BTreeSet<String>,
    pub missed: BTreeSet<String>,
    pub own: BTreeSet<String>,
    pub running: bool,
    seq: u64,
    inputs: Vec<(String, String, u64)>,
}

fn id(row: &Value) -> &str {
    row["admission_id"].as_str().unwrap_or_default()
}
fn sequence(row: &Value) -> i64 {
    row["sequence"].as_i64().unwrap_or(0)
}

impl Queue {
    pub fn new(session: &str) -> Self {
        Self {
            session: session.into(),
            ..Self::default()
        }
    }

    pub fn publish(&mut self, rows: &[Value], running: bool) {
        self.pending = rows.to_vec();
        self.running = running;
        self.seq = self.seq.saturating_add(1);
    }

    fn remember(&mut self, receipt: &Value, text: &str) -> Result<String, Failure> {
        let admission = id(receipt);
        if admission.is_empty() {
            return Err(Failure::Disconnected);
        }
        if !self.inputs.iter().any(|(k, _, _)| k == admission) {
            self.inputs.push((admission.into(), text.into(), self.seq));
        }
        Ok(admission.into())
    }

    pub fn submit_queued<T: Transport>(
        &mut self,
        c: &mut GatewayClient<T>,
        text: &str,
    ) -> Result<String, Failure> {
        let submission = c.transport.request_id();
        if self.session.is_empty() || submission.is_empty() || !self.own.insert(submission.clone())
        {
            return Err(Failure::NotSent);
        }
        let params =
            json!({"session_id":self.session,"submission_id":submission,"text":text,"queued":true});
        let result = match c.call("prompt.submit", params.clone(), None) {
            Err(Failure::Timeout | Failure::Disconnected) => {
                // Reauthorization is required even when only recovering a lost receipt.
                c.call("prompt.submit", params, None).map_err(|e| {
                    if e == Failure::NotSent {
                        Failure::Disconnected
                    } else {
                        e
                    }
                })
            }
            result => result,
        }?;
        self.remember(&result, text)
    }

    fn fresh(&self) -> impl Iterator<Item = &(String, String, u64)> {
        self.inputs
            .iter()
            .filter(|(k, _, seq)| *seq >= self.seq && !self.pending.iter().any(|r| id(r) == k))
    }

    pub fn published_queue(&self) -> Vec<&str> {
        self.pending
            .iter()
            .filter(|r| r["status"] == "queued")
            .map(|r| r["text"].as_str().unwrap_or(""))
            .chain(self.fresh().map(|(_, text, _)| text.as_str()))
            .collect()
    }

    pub fn queued_rows<T: Transport>(&mut self, c: &mut GatewayClient<T>) -> Vec<(String, String)> {
        let mut rows: Vec<_> = self
            .pending
            .iter()
            .filter(|r| r["status"] == "queued" && !id(r).is_empty())
            .map(|r| {
                (
                    sequence(r),
                    id(r).to_owned(),
                    r["text"].as_str().unwrap_or("").to_owned(),
                )
            })
            .collect();
        for (k, text, _) in &self.inputs {
            let receipt = c.call(
                "prompt.receipt",
                json!({"session_id":self.session,"admission_id":k}),
                None,
            );
            if receipt.is_err() && rows.iter().any(|r| &r.1 == k) {
                continue;
            }
            rows.retain(|r| &r.1 != k);
            match receipt {
                Ok(r) if r["status"] == "queued" => {
                    rows.push((sequence(&r), k.clone(), text.clone()))
                }
                Ok(_) => {
                    self.missed.insert(k.clone());
                }
                Err(_) => rows.push((1_i64 << 62, k.clone(), text.clone())),
            }
        }
        rows.sort_by_key(|r| r.0);
        rows.into_iter().map(|(_, k, s)| (k, s)).collect()
    }

    fn own_head(&self) -> Option<&str> {
        if self.pending.iter().any(|r| r["status"] == "unknown") {
            return None;
        }
        let head = self
            .pending
            .iter()
            .filter(|r| r["status"] == "queued" && !id(r).is_empty())
            .min_by_key(|r| sequence(r))
            .map(id)
            .or_else(|| self.fresh().next().map(|r| r.0.as_str()))?;
        (self.inputs.iter().any(|r| r.0 == head) && !self.adopted.contains(head)).then_some(head)
    }

    pub fn cancel<T: Transport>(
        &mut self,
        c: &mut GatewayClient<T>,
        admission: &str,
    ) -> Result<&'static str, Failure> {
        let r = c.call(
            "prompt.cancel",
            json!({"session_id":self.session,"admission_id":admission}),
            None,
        )?;
        if r["status"] == "terminal" && r["outcome"] == "cancelled" {
            self.inputs.retain(|r| r.0 != admission);
            self.missed.remove(admission);
            return Ok("cancelled");
        }
        self.missed.insert(admission.into());
        Ok(
            if r["status"] == "started" || r["outcome"] == "interrupted" {
                "stopped"
            } else {
                "started"
            },
        )
    }

    pub fn replace<T: Transport>(
        &mut self,
        c: &mut GatewayClient<T>,
        admission: &str,
        text: &str,
    ) -> Result<String, Failure> {
        let submission = c.transport.request_id();
        if submission.is_empty() || !self.own.insert(submission.clone()) {
            return Err(Failure::NotSent);
        }
        let r = c.call(
            "prompt.replace_queued",
            json!({"session_id":self.session,"admission_id":admission,
            "submission_id":submission,"text":text}),
            None,
        )?;
        if id(&r).is_empty() {
            return Err(Failure::Disconnected);
        }
        self.inputs.retain(|r| r.0 != admission);
        self.remember(&r, text)
    }
}

pub struct OwnQueueHold {
    admission: String,
    seq: u64,
    idle_left: u8,
    deadline: Instant,
}

impl OwnQueueHold {
    pub fn begin(q: &Queue, now: Instant, typed_while_idle: bool) -> Option<Self> {
        if !typed_while_idle {
            return None;
        }
        Some(Self {
            admission: q.own_head()?.into(),
            seq: q.seq,
            idle_left: u8::from(q.running),
            deadline: now + Duration::from_secs(OWN_QUEUE_HOLD_S),
        })
    }

    pub fn done(&mut self, q: &Queue, now: Instant, taken: Option<&str>) -> bool {
        if taken == Some(self.admission.as_str()) || now >= self.deadline {
            return true;
        }
        if q.own_head() != Some(self.admission.as_str()) {
            return !q.adopted.contains(&self.admission);
        }
        if q.seq != self.seq {
            self.seq = q.seq;
            if !q.running {
                if self.idle_left == 0 {
                    return true;
                }
                self.idle_left -= 1;
            }
        }
        false
    }
}

crate::native::failure::named! {
    QueueOutcomeUnknown: ["GatewayClientError", "ValueError", "Exception"],
}

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        admission_id,
        sequence || 0,
        status,
        text || "",
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Receipt {
        outcome,
        sequence || 0,
        status,
    }
}

crate::native::inputs::required! {
    Row {
        admission_id,
    }
}

crate::native::inputs::checks! {
    Receipt {
        outcome_is_cancelled ["outcome"] eq => "cancelled",
        outcome_is_interrupted ["outcome"] eq => "interrupted",
        status_is_queued ["status"] eq => "queued",
        status_is_started ["status"] eq => "started",
        status_is_terminal ["status"] eq => "terminal",
    }
    Row {
        status_is_queued ["status"] eq => "queued",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owner_list_supersedes_local_admission() {
        let mut q = Queue::new("s");
        q.remember(&json!({"admission_id":"a"}), "typed").unwrap();
        assert_eq!(q.published_queue(), ["typed"]);
        let now = Instant::now();
        let mut hold = OwnQueueHold::begin(&q, now, true).unwrap();
        q.publish(&[json!({"admission_id":"b","status":"unknown"})], false);
        assert!(hold.done(&q, now, None));
        assert!(q.published_queue().is_empty());
        assert!(OwnQueueHold::begin(&q, now, true).is_none());
    }
}
