//! One gate per live session. The host supplies identity, policy and a trusted human UI.
use super::tool_policy::{Decision, Policy};
use crate::session_rules::tool_call_entries::canonical_name;
use rusqlite::Connection;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Once,
    Session,
    Always,
    Deny,
}

type Prompt = Box<dyn FnMut(&str, &Value, bool) -> Choice + Send>;

#[derive(Default)]
pub struct Gate {
    pub policy: Policy,
    prompt: Option<Prompt>,
    session: HashSet<[u8; 32]>,
    durable: Option<(Connection, [String; 3])>,
}

impl Gate {
    /// The callback must not be connected to the model's response stream.
    pub fn new(
        policy: Policy,
        prompt: impl FnMut(&str, &Value, bool) -> Choice + Send + 'static,
    ) -> Self {
        Self {
            policy,
            prompt: Some(Box::new(prompt)),
            ..Self::default()
        }
    }

    /// Use a dedicated, access-controlled local database. Without one, Always is disabled.
    pub fn with_storage(
        mut self,
        db: Connection,
        tenant: &str,
        user: &str,
        connection: &str,
    ) -> Result<Self, &'static str> {
        let identity = [tenant, user, connection];
        if identity.iter().any(|s| s.trim().is_empty()) {
            return Err("missing approval scope");
        }
        db.execute(
            "CREATE TABLE IF NOT EXISTS tool_grants (digest BLOB PRIMARY KEY NOT NULL)",
            [],
        )
        .map_err(|_| "approval storage unavailable")?;
        self.durable = Some((db, identity.map(str::to_owned)));
        self.session.clear();
        Ok(self)
    }

    fn key(&self, name: &str, args: &Value) -> Result<[u8; 32], &'static str> {
        let scope = self.durable.as_ref().map(|(_, scope)| scope);
        let data = serde_json::to_vec(&("amateras.tool.v1", scope, canonical_name(name), args))
            .map_err(|_| "invalid invocation")?;
        Ok(Sha256::digest(data).into())
    }

    pub fn revoke(&mut self, name: &str, args: &Value) -> Result<(), &'static str> {
        let key = self.key(name, args)?;
        self.session.remove(&key);
        if let Some((db, _)) = &self.durable {
            db.execute("DELETE FROM tool_grants WHERE digest=?1", [key.as_slice()])
                .map_err(|_| "approval revocation failed")?;
        }
        Ok(())
    }

    fn lookup(&self, key: &[u8; 32]) -> Result<bool, &'static str> {
        if self.session.contains(key) {
            return Ok(true);
        }
        let Some((db, _)) = &self.durable else {
            return Ok(false);
        };
        db.query_row(
            "SELECT EXISTS(SELECT 1 FROM tool_grants WHERE digest=?1)",
            [key.as_slice()],
            |r| r.get(0),
        )
        .map_err(|_| "approval lookup failed")
    }
    /// Check a previously granted invocation without presenting a prompt.
    pub fn remembered(&self, name: &str, args: &Value) -> Result<bool, &'static str> {
        let name = canonical_name(name);
        if name.is_empty() || !args.is_object() {
            return Err("invalid invocation");
        }
        if self.policy.evaluate(name, args) == Decision::Deny {
            return Ok(false);
        }
        self.lookup(&self.key(name, args)?)
    }
    pub fn authorize(&mut self, name: &str, args: &Value) -> Result<(), &'static str> {
        let name = canonical_name(name);
        if name.is_empty() || !args.is_object() {
            return Err("invalid invocation");
        }
        self.authorize_with_minimum(name, args, Decision::Allow)
    }
    pub(crate) fn authorize_with_minimum(
        &mut self,
        name: &str,
        args: &Value,
        minimum: Decision,
    ) -> Result<(), &'static str> {
        match self.policy.evaluate(name, args).max(minimum) {
            Decision::Allow => return Ok(()),
            Decision::Deny => return Err("tool denied by policy"),
            Decision::Ask => {}
        }
        let key = self.key(name, args)?;
        if self.lookup(&key)? {
            return Ok(());
        }
        let ask = self.prompt.as_mut().ok_or("human approval required")?;
        match ask(name, args, self.durable.is_some()) {
            Choice::Deny => return Err("approval refused"),
            Choice::Once => {}
            Choice::Session => {
                self.session.insert(key);
            }
            Choice::Always => {
                let (db, _) = self.durable.as_ref().ok_or("permanent approval disabled")?;
                db.execute(
                    "INSERT OR REPLACE INTO tool_grants(digest) VALUES (?1)",
                    [key.as_slice()],
                )
                .map_err(|_| "approval write failed")?;
            }
        }
        Ok(())
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("AMATERAS_YOLO_MODE", InputType::Text, None)]
};

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct Unattended {
        name: String,
        cfg_key: String,
        clause: String,
        scope: String,
        trust: String,
        person_asked: bool => false,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct GateSpec {
        noun: String,
        transport: bool,
        user_approved: bool,
        redact_cli: bool,
        pending_keys: bool,
        notify_failed: String,
        gateway_refused: String,
        transport_denied: String,
        cli_timeout: String,
        cli_denied: String,
        smart_log: String,
    }
}

pub fn matches_consent_answers(value: &str) -> bool {
    matches!(value, "once" | "session" | "always")
}

pub fn matches_user_summary_outcomes(value: &str) -> bool {
    matches!(
        value,
        "denied" | "timeout" | "notify_failed" | "cancelled" | "blocked" | "preapproved"
    )
}

pub fn matches_user_summary_nouns(value: &str) -> bool {
    matches!(value, "command" | "code" | "action")
}

pub fn lookup_choice_aliases(key: &str) -> Option<&'static str> {
    match key {
        "approve" | "approved" | "allow" => Some("once"),
        _ => None,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Job {
        name || "",
        summary || "",
    }
}

pub const DENIAL_TALLY_MAX_SESSIONS: usize = 256;

crate::native::inputs::required! {
    Ask {
        session_key,
    }
    Decision {
        cancelled,
        choice,
        resolved,
    }
    Effective {
        command_allowlist,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Effective {
        command_allowlist ["command_allowlist"],
    }
    Fmt {
        reason ["reason"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Decision {
        cancelled,
        include,
        notify_failed,
        reason,
    }
}

crate::native::inputs::edits! {
    Fmt {
        pop_deny_reason remove ["deny_reason"] => null,
    }
}

crate::native::inputs::assign! {
    Config {
        set_command_allowlist ["command_allowlist"],
    }
    Data {
        set_boundary ["boundary"],
        set_runs_on ["runs_on"],
        set_smart_denied ["smart_denied"] => true,
    }
    Result {
        set_include ["include"],
    }
}

crate::native::inputs::checks! {
    Decision {
        has_cancelled ["cancelled"] truthy,
        has_notify_failed ["notify_failed"] truthy,
    }
}

use super::notify_lease::NotifyLease;
use crate::gateway::approval_actor::{Actor, Authority};
use std::{
    collections::{BTreeSet, VecDeque},
    sync::{
        mpsc::{self, Receiver, Sender},
        Arc, Mutex,
    },
};

/// A withdrawal or expiry is not a denial by the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Settlement {
    Answer {
        choice: Choice,
        include: Option<Vec<i64>>,
        reason: Option<String>,
    },
    Withdrawn(String),
    Expired,
}

struct Delivery {
    answer: Sender<Settlement>,
    observers: Vec<Sender<Settlement>>,
}
type Ticket = Arc<Mutex<Option<Delivery>>>;

// A revoked dispatch lease and an answer may race. Taking the sender is the
// commit point. No host callback runs while the ticket is locked.
fn finish(ticket: &Ticket, result: Settlement) -> bool {
    let Some(delivery) = ticket.lock().unwrap_or_else(|e| e.into_inner()).take() else {
        return false;
    };
    let delivered = delivery.answer.send(result.clone()).is_ok();
    for observer in delivery.observers {
        let _ = observer.send(result.clone());
    }
    delivered
}

struct Waiting {
    route: String,
    id: String,
    authority: Authority,
    ticket: Ticket,
    deadline: Option<f64>,
    background: bool,
    optional: bool,
    card_deny_only: bool,
    text_deny_only: bool,
    session: bool,
    permanent: bool,
    jobs: BTreeSet<i64>,
}
impl Waiting {
    fn active(&self) -> bool {
        self.ticket.lock().is_ok_and(|v| v.is_some())
    }
    fn decision(
        &self,
        choice: Choice,
        include: Option<&[i64]>,
        reason: Option<&str>,
    ) -> Result<Settlement, &'static str> {
        let choice = match choice {
            Choice::Always if !self.permanent => {
                if self.session {
                    Choice::Session
                } else {
                    Choice::Once
                }
            }
            Choice::Session if !self.session => return Err("invalid_params"),
            choice => choice,
        };
        let include = match include {
            Some(indices)
                if !self.jobs.is_empty() && indices.iter().all(|i| self.jobs.contains(i)) =>
            {
                Some(
                    indices
                        .iter()
                        .copied()
                        .collect::<BTreeSet<_>>()
                        .into_iter()
                        .collect(),
                )
            }
            Some(_) => return Err("invalid_params"),
            None => None,
        };
        Ok(Settlement::Answer {
            choice,
            include,
            reason: reason.filter(|s| !s.is_empty()).map(String::from),
        })
    }
}

/// One owner-loop queue per session incarnation. Call tick with owner time
/// before inspecting it. Entries retain only decision metadata, not commands.
#[derive(Default)]
pub struct GatewayQueue {
    waiting: VecDeque<Waiting>,
    used: HashSet<String>,
    now: Option<f64>,
}
impl GatewayQueue {
    pub fn tick(&mut self, now: f64) -> Result<(), &'static str> {
        if !now.is_finite() || self.now.is_some_and(|prior| prior > now) {
            return Err("invalid_params");
        }
        self.now = Some(now);
        self.waiting.retain(|w| {
            if w.deadline.is_some_and(|t| now >= t) {
                finish(&w.ticket, Settlement::Expired);
            }
            w.active()
        });
        Ok(())
    }
    pub(crate) fn enqueue(
        &mut self,
        route: &str,
        shown: &Value,
        authority: Authority,
        lease: Option<&NotifyLease>,
    ) -> Receiver<Settlement> {
        let (tx, rx) = mpsc::channel();
        let ticket = Arc::new(Mutex::new(Some(Delivery {
            answer: tx,
            observers: vec![],
        })));
        if let Some(lease) = lease {
            let weak = Arc::downgrade(&ticket);
            lease.on_cancel(move || {
                if let Some(ticket) = weak.upgrade() {
                    finish(&ticket, Settlement::Withdrawn("dispatch_ended".into()));
                }
            });
        }
        let id = shown["prompt_id"]
            .as_str()
            .expect("validated prompt")
            .to_owned();
        let offered = |word: &str| {
            shown["choices"]
                .as_array()
                .is_some_and(|a| a.iter().any(|v| v == word))
        };
        self.used.insert(id.clone());
        self.waiting.push_back(Waiting {
            route: route.into(),
            id,
            authority,
            ticket,
            deadline: shown["deadline_at"].as_f64(),
            background: lease.is_some(),
            optional: shown["optional"] == true,
            card_deny_only: true,
            text_deny_only: false,
            session: offered("session"),
            permanent: offered("always"),
            jobs: shown["jobs"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v["index"].as_i64())
                .collect(),
        });
        rx
    }
    pub(crate) fn is_empty(&self) -> bool {
        self.waiting.is_empty()
    }
    pub fn owns(&self, id: &str) -> bool {
        self.used.contains(id)
    }
    pub fn route(&self, id: &str) -> Option<&str> {
        self.waiting
            .iter()
            .find(|w| w.id == id && w.active())
            .map(|w| w.route.as_str())
    }
    pub fn acknowledged(&self, route: &str, id: &str) -> bool {
        self.route(id) == Some(route)
    }
    pub fn blocking_count(&self) -> usize {
        self.waiting
            .iter()
            .filter(|w| !w.optional && w.active())
            .count()
    }
    pub fn pending_ids(&self, route: &str) -> Vec<&str> {
        self.waiting
            .iter()
            .filter(|w| w.route == route && w.active())
            .map(|w| w.id.as_str())
            .collect()
    }
    fn entry(&mut self, route: &str, id: &str) -> Option<&mut Waiting> {
        self.waiting
            .iter_mut()
            .find(|w| w.route == route && w.id == id && w.active())
    }
    pub fn observe(&mut self, route: &str, id: &str) -> Option<Receiver<Settlement>> {
        let entry = self.entry(route, id)?;
        let (tx, rx) = mpsc::channel();
        entry.ticket.lock().ok()?.as_mut()?.observers.push(tx);
        Some(rx)
    }
    pub fn withdraw(&mut self, route: &str, id: &str, cause: &str) -> bool {
        self.entry(route, id)
            .is_some_and(|w| finish(&w.ticket, Settlement::Withdrawn(cause.into())))
    }
    fn cancel(&mut self, select: impl Fn(&Waiting) -> bool, cause: &str) -> usize {
        let mut count = 0;
        self.waiting.retain(|w| {
            if select(w) && finish(&w.ticket, Settlement::Withdrawn(cause.into())) {
                count += 1
            }
            w.active()
        });
        count
    }
    pub fn end_turn(&mut self, route: &str) -> usize {
        self.cancel(|w| w.route == route && !w.background, "turn_ended")
    }
    pub fn dismiss_optional(&mut self, route: &str, cause: &str) -> usize {
        self.cancel(|w| w.route == route && w.optional, cause)
    }
    pub fn restrict_text(&mut self, route: &str, id: &str) {
        if let Some(w) = self.entry(route, id) {
            w.text_deny_only = true;
            w.card_deny_only = true;
        }
    }
    pub fn card_rendered(&mut self, route: &str, id: &str, complete: bool) {
        if let Some(w) = self.entry(route, id) {
            w.card_deny_only = !complete;
        }
    }
    pub fn answer_card(
        &mut self,
        route: &str,
        id: &str,
        actor: &Actor,
        admitted: bool,
        choice: Choice,
    ) -> Result<bool, &'static str> {
        let Some(w) = self.entry(route, id) else {
            return Ok(false);
        };
        if (choice != Choice::Deny && w.card_deny_only)
            || !w.authority.may_answer(actor, choice, admitted)
        {
            return Ok(false);
        }
        let answer = w.decision(choice, None, None)?;
        Ok(finish(&w.ticket, answer))
    }
    /// Validate the complete selection before waking any waiter. A stale
    /// request never selects the next entry on the route.
    pub fn answer_text(
        &mut self,
        route: &str,
        actor: &Actor,
        reply: TextReply<'_>,
    ) -> Result<Vec<Choice>, &'static str> {
        if reply.include.is_some() && reply.ids.len() != 1 {
            return Err("invalid_params");
        }
        let mut seen = HashSet::new();
        let mut plan = vec![];
        for id in reply.ids {
            if !seen.insert(id) {
                continue;
            }
            let Some(w) = self
                .waiting
                .iter()
                .find(|w| w.route == route && w.id == *id && w.active())
            else {
                continue;
            };
            if (reply.choice != Choice::Deny && w.text_deny_only)
                || !w.authority.may_answer(actor, reply.choice, reply.admitted)
            {
                return Err("permission_denied");
            }
            plan.push((
                &w.ticket,
                w.decision(reply.choice, reply.include, reply.reason)?,
            ));
        }
        let mut granted = vec![];
        for (ticket, decision) in plan {
            if let Settlement::Answer { choice, .. } = decision {
                if finish(ticket, decision) {
                    granted.push(choice)
                }
            }
        }
        Ok(granted)
    }
    pub(crate) fn answer_viewer(
        &mut self,
        id: &str,
        choice: Choice,
        include: Option<&[i64]>,
    ) -> Result<bool, &'static str> {
        let Some(w) = self.waiting.iter().find(|w| w.id == id && w.active()) else {
            return Ok(false);
        };
        if (choice == Choice::Always && !w.permanent)
            || (choice != Choice::Deny
                && !w.jobs.is_empty()
                && include.is_none_or(<[i64]>::is_empty))
        {
            return Err("invalid_params");
        }
        Ok(finish(&w.ticket, w.decision(choice, include, None)?))
    }
}
impl Drop for GatewayQueue {
    fn drop(&mut self) {
        self.cancel(|_| true, "owner_ended");
    }
}
pub struct TextReply<'a> {
    pub ids: &'a [String],
    pub choice: Choice,
    pub admitted: bool,
    pub include: Option<&'a [i64]>,
    pub reason: Option<&'a str>,
}
