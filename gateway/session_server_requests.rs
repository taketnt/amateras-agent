//! One-shot requests scoped to an attached viewer and the live stream incarnation.
use super::session_clarify_batch::Batch;
use crate::approval::clarify_batch::settle_batch;
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;
use std::sync::mpsc::{channel, Receiver, Sender};
#[derive(PartialEq, Eq, Clone)]
pub struct Scope {
    pub profile: String,
    pub session: String,
    pub stream_generation: u64,
}
pub struct Viewer<'a> {
    pub scope: &'a Scope,
    pub transport: u64,
    pub attached: bool,
    pub respond: bool,
}
impl Viewer<'_> {
    fn may_settle(&self, scope: &Scope) -> bool {
        self.attached && self.respond && scope == self.scope
    }
}
struct Pending {
    recipients: BTreeSet<u64>,
    declined: BTreeSet<u64>,
    scope: Scope,
    id: String,
    questions: Vec<Value>,
    ids: Vec<String>,
    locked: Map<String, Value>,
    done: Sender<Value>,
}
impl Pending {
    fn frame(&self) -> Value {
        let mut params = json!({"session_id":self.scope.session,"questions":self.questions});
        if !self.locked.is_empty() {
            params["answers"] = json!(self.locked)
        }
        json!({"id":self.id,"method":"clarify","params":params})
    }
    fn finish(self, outcome: &str) {
        let _ = self
            .done
            .send(settle_batch(&self.locked, None, Some(outcome)));
    }
}
pub fn is_response_frame(frame: &Value) -> bool {
    frame.get("method").is_none()
        && frame["id"].as_str().is_some_and(|s| s.starts_with("srq-"))
        && (frame.get("result").is_some() || frame.get("error").is_some())
}
#[derive(Default)]
pub struct ServerRequests {
    open: Vec<Pending>,
}
impl ServerRequests {
    /// Use a fresh, non-reusable request id from the session authority.
    pub fn register(
        &mut self,
        scope: Scope,
        id: &str,
        batch: &Batch,
        recipients: &[u64],
    ) -> Result<(Value, Receiver<Value>), &'static str> {
        if recipients.is_empty()
            || !id.starts_with("srq-")
            || id.len() <= 4
            || self.open.iter().any(|p| p.id == id)
        {
            return Err("invalid_params");
        }
        let (done, rx) = channel();
        let p = Pending {
            recipients: recipients.iter().copied().collect(),
            declined: BTreeSet::new(),
            scope,
            id: id.into(),
            questions: batch.questions.clone(),
            ids: batch.ids.clone(),
            locked: Map::new(),
            done,
        };
        let mut frame = p.frame();
        frame["jsonrpc"] = json!("2.0");
        self.open.push(p);
        Ok((frame, rx))
    }
    /// A reply can arrive from a newly attached viewer after a replay.
    /// A decline, unlike an answer, counts only for an original recipient.
    pub fn resolve_checked(&mut self, viewer: &Viewer<'_>, frame: &Value) -> bool {
        if frame["jsonrpc"] != "2.0"
            || !is_response_frame(frame)
            || frame.get("result").is_some() == frame.get("error").is_some()
        {
            return false;
        }
        let Some(p) = self
            .open
            .iter()
            .find(|p| frame["id"] == p.id && viewer.may_settle(&p.scope))
        else {
            return false;
        };
        if let Some(error) = frame.get("error") {
            if !error["code"].is_i64() {
                return false;
            }
        } else {
            let r = &frame["result"];
            if !r.is_object()
                || r.as_object().is_some_and(|m| {
                    m.keys()
                        .any(|k| !matches!(k.as_str(), "answers" | "outcome"))
                })
                || !(r["outcome"].is_null()
                    || matches!(
                        r["outcome"].as_str(),
                        Some("submitted" | "cancelled" | "timed_out")
                    ))
            {
                return false;
            }
            if !r["answers"].is_null() {
                let Some(answers) = r["answers"].as_object() else {
                    return false;
                };
                if answers.iter().any(|(id, v)| {
                    !p.ids.contains(id)
                        || !(v.is_null() || v.as_str().is_some_and(|s| s.chars().count() <= 16384))
                }) {
                    return false;
                }
            }
        }
        self.resolve(viewer, frame)
    }
    pub fn open_requests(&self, viewer: &Viewer<'_>) -> Vec<Value> {
        self.open
            .iter()
            .filter(|p| viewer.may_settle(&p.scope))
            .map(Pending::frame)
            .collect()
    }
    pub(super) fn lock_answer(
        &mut self,
        viewer: &Viewer<'_>,
        id: &str,
        qid: &str,
        answer: Value,
    ) -> Result<Option<Vec<String>>, &'static str> {
        let Some(i) = self
            .open
            .iter()
            .position(|p| p.id == id && viewer.may_settle(&p.scope))
        else {
            return Ok(None);
        };
        let p = &mut self.open[i];
        if !p.ids.iter().any(|k| k == qid) {
            return Err("invalid_params");
        }
        p.locked.insert(qid.into(), answer);
        let remaining: Vec<_> = p
            .ids
            .iter()
            .filter(|k| !p.locked.contains_key(*k))
            .cloned()
            .collect();
        if remaining.is_empty() {
            self.open.remove(i).finish("submitted")
        }
        Ok(Some(remaining))
    }
    pub fn resolve(&mut self, viewer: &Viewer<'_>, frame: &Value) -> bool {
        if !is_response_frame(frame) {
            return false;
        }
        let Some(i) = self
            .open
            .iter()
            .position(|p| frame["id"] == p.id && viewer.may_settle(&p.scope))
        else {
            return false;
        };
        if matches!(frame["error"]["code"].as_i64(), Some(4404 | -32601)) {
            let p = &mut self.open[i];
            if !p.recipients.contains(&viewer.transport) {
                return false;
            }
            p.declined.insert(viewer.transport);
            if p.declined != p.recipients {
                return true;
            }
        }
        let p = self.open.remove(i);
        let result = frame.get("result").filter(|_| frame.get("error").is_none());
        let _ = p.done.send(settle_batch(&p.locked, result, None));
        true
    }
    pub fn withdraw(&mut self, scope: &Scope, id: &str, timed_out: bool) -> Option<Value> {
        let i = self
            .open
            .iter()
            .position(|p| p.id == id && p.scope == *scope)?;
        self.open
            .remove(i)
            .finish(if timed_out { "timed_out" } else { "cancelled" });
        Some(
            json!({"id":id,"method":"clarify","reason":if timed_out{"timeout"}else{"interrupted"}}),
        )
    }
}

/// The host supplies the authenticated fanout and enforces the session timeout.
/// No mutex is held while calling the transport or waiting on the answer.
pub trait RequestStream {
    fn recipients(&self) -> Vec<u64>;
    fn write(&self, frame: &Value) -> bool;
    fn cancel(&self, event: Value);
    fn interrupted(&self) -> bool;
}
pub fn ask_viewer_result(
    requests: &std::sync::Mutex<ServerRequests>,
    scope: &Scope,
    id: &str,
    batch: &Batch,
    stream: &impl RequestStream,
    timeout: Option<std::time::Duration>,
) -> Option<Value> {
    use std::{
        sync::mpsc::RecvTimeoutError,
        time::{Duration, Instant},
    };
    let recipients = stream.recipients();
    let (frame, rx) = requests
        .lock()
        .ok()?
        .register(scope.clone(), id, batch, &recipients)
        .ok()?;
    let sent = stream.write(&frame);
    let start = Instant::now();
    let timeout = timeout.filter(|d| !d.is_zero());
    loop {
        let interrupted = !sent || stream.interrupted();
        let remaining = timeout.map(|t| t.saturating_sub(start.elapsed()));
        if interrupted || remaining.is_some_and(|t| t.is_zero()) {
            let cancel = requests.lock().ok()?.withdraw(scope, id, !interrupted);
            if let Some(event) = cancel {
                stream.cancel(event);
                return rx.try_recv().ok();
            }
        }
        let poll = Duration::from_millis(250);
        match rx.recv_timeout(remaining.map_or(poll, |t| t.min(poll))) {
            Ok(answer) => {
                stream.cancel(json!({"id":id,"method":"clarify","reason":"resolved"}));
                return Some(answer);
            }
            Err(RecvTimeoutError::Disconnected) => return None,
            Err(RecvTimeoutError::Timeout) => (),
        }
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Error {
        code,
    }
    Result {
        value,
    }
}

pub const REQUEST_TIMEOUT_S: usize = 120;
pub const POLL_S: f64 = 0.25;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Frame {
        error,
        id,
        result,
    }
}

crate::native::inputs::required! {
    Frame {
        id,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Frame {
        error ["error"],
        method ["method"],
        result ["result"],
    }
}
