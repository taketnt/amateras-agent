//! Explicit owner-scoped connection cards. The gateway only signals the
//! registered host; a client answer cannot attest a successful connection.
use super::{
    connector_payload::{checked, listing, snapshot, update},
    connector_refusals::{Failure, Reply},
    contracts::registry::v1,
    method_ctx::Handler,
};
use crate::{
    gateway::{session_connections, session_controls::AuthorityConnection},
    tools::connectors::{
        account::{find_or_start_operation, AccountRequest},
        contract::{SettleReason, TargetState},
        effects::Accounts,
        live::{Handle, LiveOperations},
        operation::ConnectionOperation,
        run,
    },
};
use serde_json::{json, Value};
use std::{collections::BTreeSet, sync::Arc};

const LIST: &str = "connectors.list";
const CONNECT: &str = "connectors.connect";
const STATUS: &str = "connectors.operation.status";
const WAKE: &str = "connectors.operation.wake";
const RESPOND: &str = "connection.respond";

pub(super) fn capability(method: &str) -> Option<&'static str> {
    match method {
        LIST | STATUS => Some("session:read"),
        CONNECT | WAKE | RESPOND => Some("session:control"),
        _ => None,
    }
}

/// One registry per authenticated subject, profile and ownership generation.
/// Account lookups never search the conversation registry.
pub struct Cards {
    subject: String,
    profile: String,
    generation: u64,
    account: LiveOperations,
    sessions: LiveOperations,
    effects: Accounts,
}
impl Cards {
    pub fn new(actor: &AuthorityConnection, generation: u64) -> Self {
        Self {
            subject: actor.subject().into(),
            profile: actor.profile().into(),
            generation,
            account: LiveOperations::default(),
            sessions: LiveOperations::default(),
            effects: Accounts::new(actor.profile()),
        }
    }
    /// Register a card created by the trusted session's tool execution.
    /// The session producer must not reuse an earlier operation ID.
    pub fn register(&self, operation: ConnectionOperation) -> Result<Handle, Failure> {
        if operation.profile() != self.profile
            || operation.session().is_empty()
            || operation.targets().is_empty()
        {
            return Err(Failure::NotOwner);
        }
        snapshot(&operation)?;
        self.sessions.open(operation).map_err(|_| Failure::Failed)
    }
    pub fn close_session(&self, handle: &Handle) -> bool {
        self.sessions.close(handle)
    }
    pub fn close_account(&self, handle: &Handle) -> bool {
        self.account.close(handle)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Permission {
    pub generation: u64,
    pub available: bool,
    pub manage: bool,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Signal {
    Prepare,
    Retry,
    Wake,
    Answer,
    Expired,
}

pub trait ConnectionHost {
    /// Check current ownership and the tool policy for this exact route.
    fn permission(
        &self,
        a: &AuthorityConnection,
        session: Option<&str>,
    ) -> Result<Permission, Failure>;
    fn rows(&self, session: Option<&str>) -> Result<Vec<Value>, Failure>;
    fn now(&self) -> f64;
    /// Allocate a fresh ID. Never recycle an ID after a card closes.
    fn next_id(&mut self) -> Result<String, Failure>;
    /// Queue work for the exact handle and sequence; recheck ownership before
    /// execution. No registry or operation lock is held during notification.
    fn notify(&mut self, signal: Signal, handle: Handle, event: Value);
}

pub struct WithConnections<'a, H, O> {
    pub host: &'a mut H,
    pub owner: &'a mut O,
    pub cards: &'a mut Cards,
}

fn names(p: &Value) -> Result<Vec<String>, Failure> {
    let mut result = Vec::new();
    let mut seen = BTreeSet::new();
    for key in p["connectors"].as_array().ok_or(Failure::Invalid)? {
        let key = key.as_str().ok_or(Failure::Invalid)?;
        if !seen.insert(key) {
            return Err(Failure::Invalid);
        }
        result.push(key.to_owned());
    }
    if result.is_empty()
        || ((!p["alias"].is_null() || !p["connection_id"].is_null()) && result.len() != 1)
        || p["connection_id"]
            .as_str()
            .is_some_and(|v| v.trim().is_empty() || v.chars().any(char::is_control))
    {
        return Err(Failure::Invalid);
    }
    Ok(result)
}

fn verify_answer(p: &Value) -> Result<(), Failure> {
    let answer = &p["result"];
    if !answer["settled_by"].is_null() && answer["settled_by"] != "continue" {
        return Err(Failure::InvalidAnswer);
    }
    let mut seen = BTreeSet::new();
    for row in answer["targets"].as_array().into_iter().flatten() {
        let key = row["name"].as_str().ok_or(Failure::InvalidAnswer)?;
        if !seen.insert(key) || row["status"] != "skipped" || !row["env"].is_null() {
            return Err(Failure::InvalidAnswer);
        }
    }
    if seen.is_empty() && answer["settled_by"] != "continue" {
        return Err(Failure::InvalidAnswer);
    }
    Ok(())
}

struct Route<'a> {
    actor: &'a AuthorityConnection,
    session: Option<&'a str>,
    owner: &'a Value,
    permission: Permission,
    now: f64,
}
impl<H: Handler, O: ConnectionHost> WithConnections<'_, H, O> {
    fn recheck(&self, r: &Route<'_>) -> Result<(), Failure> {
        if r.session.is_some_and(|s| !self.host.owns(r.actor, s))
            || self.owner.permission(r.actor, r.session)? != r.permission
        {
            return Err(Failure::NotOwner);
        }
        Ok(())
    }

    fn operation(&self, r: &Route<'_>, p: &Value) -> Result<Handle, Failure> {
        let id = p["op_id"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .ok_or(Failure::Invalid)?;
        let profile = r.actor.profile();
        match r.session {
            Some(s) => self.cards.sessions.get(profile, s, id),
            None => self
                .cards
                .account
                .get(profile, &format!("account:{id}"), id),
        }
        .ok_or(Failure::UnknownOperation)
    }

    fn registry(&self, r: &Route<'_>) -> &LiveOperations {
        if r.session.is_some() {
            &self.cards.sessions
        } else {
            &self.cards.account
        }
    }

    fn emit(&mut self, r: &Route<'_>, h: &Handle, signal: Signal) -> Reply {
        let (event, result) = {
            let op = h.lock().map_err(|_| Failure::Failed)?;
            (update(&op, r.owner)?, snapshot(&op)?)
        };
        self.owner.notify(signal, h.clone(), event);
        Ok(result)
    }

    fn expire(&mut self, r: &Route<'_>, handle: &Handle) -> Result<(), Failure> {
        let expired = {
            let mut op = handle.lock().map_err(|_| Failure::Failed)?;
            !op.settled()
                && op.remaining_seconds(r.now) <= 0.
                && op.settle(SettleReason::Deadline, r.now)
        };
        if expired {
            self.registry(r).close(handle);
            self.emit(r, handle, Signal::Expired)?;
            return Err(Failure::UnknownOperation);
        }
        Ok(())
    }

    fn connect(&mut self, r: &Route<'_>, p: &Value) -> Reply {
        if !r.permission.manage {
            return Err(Failure::Unavailable);
        }
        let keys = names(p)?;
        let alias = p["alias"].as_str();
        let repair_id = p["connection_id"].as_str();
        let h = if let Some(session) = r.session {
            self.cards
                .sessions
                .current(r.actor.profile(), session)
                .ok_or(Failure::UnknownOperation)?
        } else {
            if !r.permission.available {
                return Err(Failure::Unavailable);
            }
            let id = self.owner.next_id()?;
            self.recheck(r)?;
            let start = find_or_start_operation(
                &self.cards.account,
                &mut self.cards.effects,
                AccountRequest {
                    id: &id,
                    names: &keys,
                    alias,
                    repair_id,
                    action: if p["reconnect"] == true {
                        "reconnect"
                    } else {
                        "connect"
                    },
                },
                r.now,
            )
            .map_err(|_| Failure::Invalid)?;
            if start.started {
                return self.emit(r, &start.operation, Signal::Prepare);
            }
            start.operation
        };
        self.recheck(r)?;
        self.expire(r, &h)?;
        {
            let mut op = h.lock().map_err(|_| Failure::Failed)?;
            snapshot(&op)?;
            let mut retryable = false;
            for key in &keys {
                let target = op.target(key).ok_or(Failure::UnknownTarget)?;
                if target.kind == "connector" && !r.permission.available {
                    return Err(Failure::Unavailable);
                }
                if alias.is_some() && alias != target.alias.as_deref()
                    || repair_id.is_some()
                        && repair_id != target.repair_id.as_deref()
                        && repair_id != target.connection_id.as_deref()
                {
                    return Err(Failure::UnknownTarget);
                }
                if matches!(target.state(), TargetState::Failed | TargetState::Expired) {
                    retryable = true;
                }
            }
            if r.session.is_none() && !retryable {
                return snapshot(&op);
            }
            if r.session.is_some() && p["reconnect"] != true {
                return Err(Failure::Invalid);
            }
            run::reissue(&mut op, &keys, r.now).map_err(Failure::reissue)?;
        }
        self.emit(r, &h, Signal::Retry)
    }

    fn existing(&mut self, r: &Route<'_>, method: &str, p: &Value) -> Reply {
        let h = self.operation(r, p)?;
        let (before, session) = {
            let op = h.lock().map_err(|_| Failure::Failed)?;
            (snapshot(&op)?, op.session().to_string())
        };
        self.recheck(r)?;
        self.expire(r, &h)?;
        if method == STATUS {
            let op = h.lock().map_err(|_| Failure::Failed)?;
            return snapshot(&op);
        }
        if !r.permission.manage {
            return Err(Failure::Unavailable);
        }
        if before["settled"] == true {
            return Err(Failure::UnknownOperation);
        }
        if method == WAKE {
            self.emit(r, &h, Signal::Wake)?;
            return Ok(json!({"status":"ok"}));
        }
        verify_answer(p)?;
        let id = p["op_id"].as_str().ok_or(Failure::Invalid)?;
        let live = self.registry(r);
        let current = live
            .get(r.actor.profile(), &session, id)
            .ok_or(Failure::UnknownOperation)?;
        if !Arc::ptr_eq(&h, &current) {
            return Err(Failure::UnknownOperation);
        }
        let done = run::respond(
            live,
            r.actor.profile(),
            &session,
            id,
            &p["result"].to_string(),
            r.now,
            |op, _| op.snapshot()["seq"] == before["seq"],
        )
        .map_err(|_| Failure::InvalidAnswer)?;
        self.emit(r, &h, Signal::Answer)?;
        Ok(json!({"status":"ok","settled":done}))
    }
}
impl<H: Handler, O: ConnectionHost> Handler for WithConnections<'_, H, O> {
    super::method_ctx::mounted!(host);
    fn connection_card(&mut self, a: &AuthorityConnection, method: &str, p: &Value) -> Reply {
        let cap = capability(method).ok_or(Failure::Unmounted)?;
        a.authorize("session:read", p)
            .and_then(|_| a.authorize(cap, p))
            .map_err(|_| Failure::NotOwner)?;
        v1(method)
            .ok_or(Failure::Unmounted)?
            .check_input(p)
            .map_err(|_| Failure::Invalid)?;
        if self.cards.subject != a.subject() || self.cards.profile != a.profile() {
            return Err(Failure::NotOwner);
        }
        let session = if session_connections::session_owned(p) {
            let s = a.session(&p["owner"], cap).map_err(|_| Failure::NotOwner)?;
            if !self.host.owns(a, s) {
                return Err(Failure::NotOwner);
            }
            Some(s)
        } else {
            None
        };
        let permission = self.owner.permission(a, session)?;
        if permission.generation != self.cards.generation {
            return Err(Failure::NotOwner);
        }
        let now = self.owner.now();
        if !now.is_finite() {
            return Err(Failure::Failed);
        }
        let route = Route {
            actor: a,
            owner: &p["owner"],
            session,
            permission,
            now,
        };
        let value = match method {
            LIST if !permission.available || !permission.manage => {
                json!({"available":false,"connectors":[]})
            }
            LIST => listing(self.owner.rows(session)?)?,
            CONNECT => self.connect(&route, p)?,
            _ => self.existing(&route, method, p)?,
        };
        self.recheck(&route)?;
        checked(method, value)
    }
}
