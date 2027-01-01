//! The embedding runtime is responsible for durable ownership and execution.
use super::server_requests::Answer;
use crate::gateway::{
    session_contract::AuthorityRefusal,
    session_controls::{denied, AuthorityConnection, ControlResult},
};
use serde_json::Value;
/// The host queues only work intended for this connection. Session access is
/// checked again immediately before a frame leaves the gateway.
pub enum Outgoing {
    Event {
        session: String,
        sequence: u64,
        name: String,
        payload: Value,
    },
    Request {
        session: String,
        method: String,
        params: Value,
        timeout_secs: u64,
    },
}
pub trait Handler {
    /// Sessionless profile access is opt-in. Do not call a session handler
    /// with a fabricated or empty session identifier.
    fn profile_preference(
        &mut self,
        _actor: &AuthorityConnection,
        _method: &str,
        _params: &Value,
    ) -> ControlResult {
        Err(denied())
    }
    fn next_outgoing(&mut self, _actor: &AuthorityConnection) -> Option<Outgoing> {
        None
    }
    fn owns(&self, actor: &AuthorityConnection, session: &str) -> bool;
    /// Explicitly enable individual compatibility methods for this actor.
    fn accepts(&self, _actor: &AuthorityConnection, _method: &str) -> bool {
        false
    }
    fn call(
        &mut self,
        _actor: &AuthorityConnection,
        _method: &str,
        _params: &Value,
    ) -> ControlResult {
        Err(AuthorityRefusal::new("unknown_method"))
    }
    fn activity(&mut self, _actor: &AuthorityConnection, _params: &Value) -> ControlResult<()> {
        Ok(())
    }
    fn answer(&mut self, _actor: &AuthorityConnection, _answer: Answer) {}
    fn owner(&self, actor: &AuthorityConnection, sid: &str) -> ControlResult<()> {
        if sid.is_empty() || !self.owns(actor, sid) {
            Err(denied())
        } else {
            Ok(())
        }
    }
}

/// Mount read-only discovery alongside an existing session handler.
/// The session owner remains authoritative, including after a revocation.
pub struct WithDiscovery<'a, H> {
    host: &'a mut H,
    discovery: super::methods_tools::Discovery<'a>,
}
impl<'a, H: Handler> WithDiscovery<'a, H> {
    pub fn new(host: &'a mut H, discovery: super::methods_tools::Discovery<'a>) -> Self {
        Self { host, discovery }
    }
}
impl<H: Handler> Handler for WithDiscovery<'_, H> {
    fn owns(&self, actor: &AuthorityConnection, sid: &str) -> bool {
        self.host.owns(actor, sid)
    }
    fn owner(&self, actor: &AuthorityConnection, sid: &str) -> ControlResult<()> {
        self.host.owner(actor, sid)
    }
    fn accepts(&self, actor: &AuthorityConnection, method: &str) -> bool {
        if super::methods_tools::discovery_method(method) {
            return self.discovery.accepts(actor, method);
        }
        self.host.accepts(actor, method)
    }
    fn call(&mut self, actor: &AuthorityConnection, method: &str, p: &Value) -> ControlResult {
        if !super::methods_tools::discovery_method(method) {
            return self.host.call(actor, method, p);
        }
        // A catalog may contain project-specific skills even when the caller
        // omits session_id. Never let a profile-wide request bypass ownership.
        if let Some(sid) = self.discovery.session_id() {
            self.host.owner(actor, sid)?;
        }
        self.discovery.call(actor, method, p)
    }
    fn profile_preference(
        &mut self,
        actor: &AuthorityConnection,
        method: &str,
        p: &Value,
    ) -> ControlResult {
        self.host.profile_preference(actor, method, p)
    }
    fn next_outgoing(&mut self, actor: &AuthorityConnection) -> Option<Outgoing> {
        self.host.next_outgoing(actor)
    }
    fn activity(&mut self, actor: &AuthorityConnection, p: &Value) -> ControlResult<()> {
        self.host.activity(actor, p)
    }
    fn answer(&mut self, actor: &AuthorityConnection, answer: Answer) {
        self.host.answer(actor, answer)
    }
}
