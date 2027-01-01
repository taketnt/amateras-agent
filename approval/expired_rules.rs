//! Expired prompts can propose a future rule. They never execute or approve
//! the original action. Only the trusted host supplies rule keys and identity.
use super::gate::Choice;
use crate::gateway::approval_actor::{Actor, Authority};
use serde_json::{json, Value};
use std::{
    collections::{HashSet, VecDeque},
    sync::{Condvar, Mutex, MutexGuard},
    time::{Duration, Instant},
};

const TTL: Duration = Duration::from_secs(1800);
const SAVE_WAIT: Duration = Duration::from_secs(10);
const PER_SESSION: usize = 8;
const MAX_SESSIONS: usize = 256;
pub fn rule_proposal(
    keys: &[String],
    allow_permanent: bool,
    known: &HashSet<String>,
) -> Option<Value> {
    if !allow_permanent || keys.is_empty() {
        return None;
    }
    let mut unique = Vec::new();
    for key in keys {
        if key.trim().is_empty() || !known.contains(key) {
            return None;
        }
        if !unique.contains(key) {
            unique.push(key.clone())
        }
    }
    Some(json!({"kind":"command_patterns","scope":"profile","pattern_keys":unique}))
}
pub fn rule_proposal_field(
    keys: &[String],
    allow_permanent: bool,
    kind: &str,
    known: &HashSet<String>,
) -> Value {
    if matches!(kind, "command" | "code") {
        if let Some(v) = rule_proposal(keys, allow_permanent, known) {
            return json!({"rule_proposal":v});
        }
    }
    json!({})
}
/// The backing store must be bound to the authenticated profile and use a
/// compare-and-swap write with verification. No model input defines a rule.
pub trait RuleStore {
    fn profile_key(&self) -> &str;
    fn profile_exists(&self) -> bool;
    fn has_pending_request(&self, session: &str, request: &str) -> bool;
    fn allowed_keys(&self) -> HashSet<String>;
    fn covers(&self, keys: &[String]) -> Result<bool, String>;
    fn save_permanent_grants(&mut self, keys: &[String]) -> Result<(), String>;
}
struct Record {
    session: String,
    request: String,
    profile: String,
    keys: Vec<String>,
    authority: Authority,
    expired_at: Instant,
    saving: bool,
    saved: bool,
}
#[derive(Default)]
pub struct ExpiredRules {
    records: Mutex<VecDeque<Record>>,
    settled: Condvar,
}
impl ExpiredRules {
    fn lock(&self) -> MutexGuard<'_, VecDeque<Record>> {
        let mut records = self.records.lock().unwrap_or_else(|e| e.into_inner());
        records.retain(|r| r.saving || r.expired_at.elapsed() <= TTL);
        records
    }
    pub fn forget_session(&self, session: &str) {
        self.lock().retain(|r| r.session != session);
        self.settled.notify_all();
    }
    pub fn record_expired(
        &self,
        session: &str,
        data: &Value,
        authority: Authority,
        store: &impl RuleStore,
    ) -> bool {
        let Some(request) = data["request_id"].as_str().filter(|v| !v.trim().is_empty()) else {
            return false;
        };
        if session.trim().is_empty() || !store.profile_exists() || store.profile_key().is_empty() {
            return false;
        }
        let p = &data["rule_proposal"];
        let Ok(keys) = serde_json::from_value::<Vec<String>>(p["pattern_keys"].clone()) else {
            return false;
        };
        if rule_proposal(
            &keys,
            data["allow_permanent"] == true,
            &store.allowed_keys(),
        )
        .as_ref()
            != Some(p)
        {
            return false;
        }
        let mut records = self.lock();
        if records
            .iter()
            .any(|r| r.session == session && r.request == request)
        {
            return false;
        }
        if records.iter().filter(|r| r.session == session).count() >= PER_SESSION {
            let Some(i) = records
                .iter()
                .position(|r| r.session == session && !r.saving)
            else {
                return false;
            };
            records.remove(i);
        }
        let sessions: HashSet<_> = records.iter().map(|r| r.session.clone()).collect();
        if !sessions.contains(session) && sessions.len() >= MAX_SESSIONS {
            let mut recency = std::collections::HashMap::new();
            let mut busy = HashSet::new();
            for r in records.iter() {
                recency.insert(r.session.clone(), r.expired_at);
                if r.saving {
                    busy.insert(r.session.clone());
                }
            }
            let Some((old, _)) = recency
                .into_iter()
                .filter(|(k, _)| !busy.contains(k))
                .min_by_key(|(_, t)| *t)
            else {
                return false;
            };
            records.retain(|r| r.session != old);
        }
        records.push_back(Record {
            session: session.into(),
            request: request.into(),
            profile: store.profile_key().into(),
            keys,
            authority,
            expired_at: Instant::now(),
            saving: false,
            saved: false,
        });
        true
    }
    pub fn save_rule(
        &self,
        session: &str,
        request: &str,
        actor: &Actor,
        admitted: bool,
        store: &mut impl RuleStore,
    ) -> Value {
        let reply = |status: &str| json!({"status":status});
        if store.has_pending_request(session, request) {
            return reply("pending");
        }
        let deadline = Instant::now() + SAVE_WAIT;
        let mut records = self.lock();
        let (keys, profile, expired, saved) = loop {
            let Some(row) = records
                .iter_mut()
                .find(|r| r.session == session && r.request == request)
            else {
                return reply("unknown");
            };
            if row.expired_at.elapsed() > TTL {
                return reply("unknown");
            }
            if !row.authority.may_answer(actor, Choice::Always, admitted) {
                return reply("not_allowed");
            }
            if !row.saving {
                row.saving = true;
                break (
                    row.keys.clone(),
                    row.profile.clone(),
                    row.expired_at,
                    row.saved,
                );
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return reply("not_saved");
            }
            records = self
                .settled
                .wait_timeout(records, left)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        };
        drop(records);
        let mut ticket = Ticket {
            rules: self,
            session,
            request,
            expired,
            saved: false,
        };
        if profile != store.profile_key()
            || rule_proposal(&keys, true, &store.allowed_keys()).is_none()
        {
            return reply("not_allowed");
        }
        if !store.profile_exists() {
            return reply("profile_gone");
        }
        let status = match store.covers(&keys) {
            Ok(true) if saved => "already_saved",
            Ok(true) => "already_covered",
            Err(_) => return reply("not_saved"),
            Ok(false) => {
                if store.has_pending_request(session, request) {
                    return reply("pending");
                }
                if !ticket.current() {
                    return reply("unknown");
                }
                if store.save_permanent_grants(&keys).is_err()
                    || !matches!(store.covers(&keys), Ok(true))
                {
                    return reply("not_saved");
                }
                "saved"
            }
        };
        ticket.saved = true;
        json!({"status":status,"pattern_keys":keys})
    }
}
struct Ticket<'a> {
    rules: &'a ExpiredRules,
    session: &'a str,
    request: &'a str,
    expired: Instant,
    saved: bool,
}
impl Ticket<'_> {
    fn matches(&self, r: &Record) -> bool {
        r.session == self.session
            && r.request == self.request
            && r.expired_at == self.expired
            && r.saving
    }
    fn current(&self) -> bool {
        self.expired.elapsed() <= TTL && self.rules.lock().iter().any(|r| self.matches(r))
    }
}
impl Drop for Ticket<'_> {
    fn drop(&mut self) {
        let mut records = self.rules.lock();
        if let Some(r) = records.iter_mut().find(|r| self.matches(r)) {
            r.saved = self.saved;
            r.saving = false;
        }
        self.rules.settled.notify_all();
    }
}

crate::hermes_cli::config::readers! {
    Cfg {
        approvers_only,
        approvers,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        allow_permanent,
        request_id,
        rule_proposal,
    }
}

pub const TTL_S: usize = 30 * 60;
pub const SAVE_WAIT_S: f64 = 10.0;

crate::native::inputs::required! {
    Rec {
        expired_at,
    }
    Record {
        allow_permanent,
        home_key,
        home_override,
        proposal,
        state,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        approvers,
        approvers_only,
    }
}

crate::native::inputs::assign! {
    Record {
        set_state ["state"],
    }
}

crate::native::inputs::checks! {
    Cfg {
        approvers_only_is_true ["approvers_only"] eq => true,
    }
    Data {
        allow_permanent_is_true ["allow_permanent"] eq => true,
    }
}
