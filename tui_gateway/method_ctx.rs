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
