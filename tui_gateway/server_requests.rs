//! Outstanding requests are local to an authenticated transport.
use super::contracts::registry::{lookup, Kind};
use serde_json::{json, Value};
use std::collections::BTreeMap;
struct Pending {
    session: String,
    method: String,
    frame: Value,
    expires: u64,
}
#[derive(Default)]
pub struct Requests {
    pending: BTreeMap<String, Pending>,
    serial: u64,
}
pub struct Answer {
    pub session: String,
    pub method: String,
    pub id: String,
    pub result: Option<Value>,
}
impl Requests {
    pub fn clear(&mut self) {
        self.pending.clear()
    }
    pub fn send(
        &mut self,
        session: &str,
        method: &str,
        params: &Value,
        now: u64,
        timeout: u64,
    ) -> Result<Value, &'static str> {
        let spec = lookup(Kind::ServerRequest, method).ok_or("unknown server request")?;
        if session.is_empty()
            || timeout == 0
            || self.pending.len() >= 256
            || params.get("session_id").is_some_and(|v| v != session)
            || spec.check_input(params).is_err()
        {
            return Err("invalid server request");
        }
        self.serial = self
            .serial
            .checked_add(1)
            .ok_or("request sequence exhausted")?;
        let id = format!("server-{}", self.serial);
        let frame = json!({"jsonrpc":"2.0","method":method,"params":params,"id":id});
        self.pending.insert(
            id,
            Pending {
                session: session.into(),
                method: method.into(),
                frame: frame.clone(),
                expires: now.saturating_add(timeout),
            },
        );
        Ok(frame)
    }
    pub fn open(&self, session: &str) -> Vec<Value> {
        self.pending.values().filter(|p|p.session==session).map(|p|json!({"id":p.frame["id"],"method":p.frame["method"],"params":p.frame["params"]})).collect()
    }
    pub fn cancel(&mut self, session: &str) -> usize {
        let before = self.pending.len();
        self.pending.retain(|_, p| p.session != session);
        before - self.pending.len()
    }
    pub fn expire(&mut self, now: u64) -> Vec<Answer> {
        let mut expired = vec![];
        self.pending.retain(|id, p| {
            if p.expires > now {
                return true;
            }
            expired.push(Answer {
                id: id.clone(),
                method: p.method.clone(),
                session: p.session.clone(),
                result: None,
            });
            false
        });
        expired
    }
    pub fn resolve(&mut self, frame: &Value, now: u64) -> Option<Answer> {
        if frame["jsonrpc"] != "2.0"
            || frame.get("method").is_some()
            || frame.get("result").is_some() == frame.get("error").is_some()
        {
            return None;
        }
        let id = frame["id"].as_str()?;
        let pending = self.pending.get(id)?;
        if pending.expires <= now {
            return None;
        }
        let spec = lookup(Kind::ServerRequest, &pending.method)?;
        let result = frame.get("result");
        if let Some(v) = result {
            spec.check_output(v).ok()?
        } else if !frame["error"]["code"].is_i64() {
            return None;
        }
        let p = self.pending.remove(id)?;
        Some(Answer {
            session: p.session,
            method: p.method,
            id: id.into(),
            result: result.cloned(),
        })
    }
}
