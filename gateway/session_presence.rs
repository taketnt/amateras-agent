//! Transport-scoped presence. Supply the server's monotonic receipt time and sequence.
use super::session_client::{client_kind, normalized_client};
use serde_json::{json, Value};
use std::collections::{BTreeSet, VecDeque};
pub const MAX_SESSIONS: usize = 16;
pub const MAX_SESSION_ID_CHARS: usize = 256;
pub const INPUT_METHODS: [&str; 10] = [
    "prompt.submit",
    "prompt.steer_queued",
    "prompt.replace_queued",
    "prompt.resume_queue",
    "prompt.send_queued_next",
    "approval.respond",
    "clarify.respond",
    "session.interrupt",
    "session.steer",
    "session.redirect",
];
pub type ReceiptOrder = (f64, u64);
pub type Reading = (f64, &'static str, Option<bool>);
fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.chars().count() <= MAX_SESSION_ID_CHARS
}
pub fn activity_problem(p: &Value) -> Option<&'static str> {
    if !p["sessions"].as_array().is_some_and(|a| {
        a.len() <= MAX_SESSIONS && a.iter().all(|s| s.as_str().is_some_and(valid_id))
    }) {
        return Some("sessions must be a list of at most 16 session ids of at most 256 characters");
    }
    if !p["idle_seconds"]
        .as_f64()
        .is_some_and(|s| s.is_finite() && s >= 0.0)
    {
        return Some("idle_seconds must be a number >= 0");
    }
    if !matches!(p["basis"].as_str(), Some("page" | "system")) {
        return Some("basis must be system or page");
    }
    if !p["can_alert"].is_null() && !p["can_alert"].is_boolean() {
        return Some("can_alert must be a boolean or null");
    }
    if p.get("away").is_some_and(|v| !v.is_boolean()) {
        return Some("away must be a boolean");
    }
    None
}
#[derive(Clone, Copy)]
struct Record {
    input: f64,
    basis: &'static str,
    alert: Option<bool>,
    receipt: ReceiptOrder,
}
fn read_pair(seen: Option<Record>, report: Option<Record>, now: f64) -> Option<Reading> {
    if !now.is_finite() {
        return None;
    }
    let newest = match (seen, report) {
        (Some(s), Some(r)) if s.input > r.input => Record {
            alert: if r.alert == Some(false) && s.input > r.receipt.0 {
                None
            } else {
                r.alert
            },
            ..s
        },
        (_, Some(r)) => r,
        (s, None) => s?,
    };
    Some(((now - newest.input).max(0.0), newest.basis, newest.alert))
}
#[derive(Default)]
pub struct ClientPresence {
    seen: VecDeque<((String, String), Record)>,
    reports: VecDeque<(String, Record)>,
    client_seen: Option<Record>,
    client_report: Option<Record>,
    last: Option<ReceiptOrder>,
    away: Option<ReceiptOrder>,
}
fn keep<K: PartialEq>(rows: &mut VecDeque<(K, Record)>, key: K, r: Record) {
    rows.retain(|(k, _)| *k != key);
    rows.push_back((key, r));
    if rows.len() > MAX_SESSIONS {
        rows.pop_front();
    }
}
impl ClientPresence {
    pub fn touch(&mut self, profile: &str, method: &str, params: &Value, receipt: ReceiptOrder) {
        if INPUT_METHODS.contains(&method) {
            if let Some(id) = params["session_id"].as_str() {
                self.seen(profile, id, receipt)
            }
        }
    }
    pub fn seen(&mut self, profile: &str, id: &str, receipt: ReceiptOrder) {
        if !valid_id(id)
            || profile.is_empty()
            || !receipt.0.is_finite()
            || self.away.is_some_and(|v| receipt <= v)
        {
            return;
        }
        let key = (profile.into(), id.into());
        let r = Record {
            input: receipt.0,
            basis: "input",
            alert: None,
            receipt,
        };
        if !self
            .seen
            .iter()
            .any(|(k, v)| k == &key && v.receipt > receipt)
        {
            keep(&mut self.seen, key, r);
        }
        if self.client_seen.is_none_or(|old| old.receipt <= receipt) {
            self.client_seen = Some(r);
        }
    }
    pub fn clear(&mut self, order: Option<ReceiptOrder>) {
        let Some(at) = order else {
            *self = Self::default();
            return;
        };
        if !at.0.is_finite() || self.last.is_some_and(|r| r > at) {
            return;
        }
        self.last = Some(at);
        self.away = Some(at);
        self.reports.clear();
        self.client_report = None;
        self.seen.retain(|(_, v)| v.receipt > at);
        if self.client_seen.is_some_and(|v| v.receipt <= at) {
            self.client_seen = None;
        }
    }
    pub fn report(&mut self, p: &Value, receipt: ReceiptOrder) -> Result<(), &'static str> {
        if let Some(e) = activity_problem(p) {
            return Err(e);
        }
        if !receipt.0.is_finite() || receipt.0 < 0.0 {
            return Err("invalid receipt time");
        }
        if self.last.is_some_and(|r| receipt < r) {
            return Ok(());
        }
        if p["away"] == true {
            self.clear(Some(receipt));
            return Ok(());
        }
        let sessions = p["sessions"].as_array().ok_or("invalid sessions")?;
        let active = p["can_alert"].as_bool();
        let r = Record {
            input: receipt.0 - p["idle_seconds"].as_f64().ok_or("invalid idle")?,
            basis: if p["basis"] == "page" {
                "page"
            } else {
                "system"
            },
            alert: Some(active.unwrap_or(true)),
            receipt,
        };
        self.last = Some(receipt);
        self.reports.clear();
        for id in sessions {
            keep(
                &mut self.reports,
                id.as_str().ok_or("invalid session id")?.into(),
                r,
            );
        }
        if !sessions.is_empty() || active.is_some() {
            self.client_report = Some(r);
        } else {
            self.client_report = None;
            if self.client_seen.is_some_and(|old| old.receipt <= receipt) {
                self.client_seen = None;
            }
        }
        Ok(())
    }
    pub fn detached(&mut self, id: &str, attached_anywhere: bool) {
        if !attached_anywhere {
            self.reports.retain(|(sid, _)| sid != id);
        }
    }
    pub fn read(&self, profile: &str, id: &str, now: f64, reported: bool) -> Option<Reading> {
        let observed = self
            .seen
            .iter()
            .find(|((p, s), _)| p == profile && s == id)
            .map(|(_, v)| *v);
        let report = self
            .reports
            .iter()
            .find(|(s, _)| reported && s == id)
            .map(|(_, v)| *v);
        read_pair(observed, report, now)
    }
    pub fn read_client(&self, now: f64) -> Option<Reading> {
        read_pair(self.client_seen, self.client_report, now)
    }
}
pub struct Transport<'a> {
    pub connection_id: &'a str,
    pub label: &'a Value,
    pub presence: &'a ClientPresence,
    pub closed: bool,
    pub retired: bool,
    pub attachments: &'a BTreeSet<(String, String)>,
}
fn entry(t: &Transport<'_>, reading: Option<Reading>) -> Value {
    let label = normalized_client(t.label).unwrap_or(Value::Null);
    json!({"name":label["name"],"kind":client_kind(&label),"idle_seconds":reading.map(|r|r.0),
        "basis":reading.map(|r|r.1),"can_alert":reading.and_then(|r|r.2),"connection_id":t.connection_id})
}
pub fn viewers(transports: &[Transport<'_>], profile: &str, id: &str, now: f64) -> Vec<Value> {
    let key = (profile.to_owned(), id.to_owned());
    transports
        .iter()
        .filter(|t| !t.retired && !t.closed && t.attachments.contains(&key))
        .map(|t| {
            let shared = t.attachments.iter().any(|(p, s)| p != profile && s == id);
            entry(t, t.presence.read(profile, id, now, !shared))
        })
        .collect()
}
pub fn active_clients(transports: &[Transport<'_>], now: f64) -> Vec<Value> {
    let mut seen = BTreeSet::new();
    transports
        .iter()
        .filter(|t| {
            !t.retired && !t.closed && !t.connection_id.is_empty() && seen.insert(t.connection_id)
        })
        .map(|t| entry(t, t.presence.read_client(now)))
        .collect()
}

crate::native::inputs::fields! {
    Params {
        away => false,
        basis,
        can_alert,
        idle_seconds,
        session_id,
        sessions,
    }
}

crate::native::inputs::required! {
    Params {
        away,
        basis,
        can_alert,
        idle_seconds,
        sessions,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Params {
        away ["away"],
        can_alert ["can_alert"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Identity {
        kind,
        name,
    }
}
