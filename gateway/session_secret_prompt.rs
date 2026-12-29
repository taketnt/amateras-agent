//! Local approval boundary. All secret entry, validation and storage stay inside
//! the host's private UI. No secret or prompt body is accepted by this interface.
use super::{session_controls::AuthorityConnection, session_server_requests::Viewer};
use crate::terminal_backends::local_secret_handoff::valid_env_name;
use serde_json::{json, Value};
use std::time::{Duration, Instant};
pub const SECRET_TIMEOUT_S: u64 = 120;
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    StoreSecret,
    Sudo,
    UnlockVault,
    SaveLogin,
    ConfirmCode,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Completed,
    Cancelled,
    Unavailable,
    TimedOut,
}
/// The local supervisor binds a single approved operation to a non-reusable
/// handle. The handle refers to host-side data, never a command or secret.
#[derive(Clone, PartialEq, Eq)]
pub struct LocalAction {
    pub profile: String,
    pub session: String,
    pub generation: u64,
    pub transport: u64,
    pub operation: Operation,
    pub handle: u64,
    pub subject: String,
}
pub trait LocalPromptHost {
    /// True only for a local, authenticated viewer on this exact live turn.
    fn live_local(&self, action: &LocalAction) -> bool;
    /// Atomically consume the existing operation-specific approval. The host
    /// checks its own action-to-target binding and cancellation before commit.
    fn consume_approval(&mut self, action: &LocalAction) -> bool;
    fn prompt_locally(&mut self, action: &LocalAction, deadline: Instant) -> Outcome;
    fn cancelled(&self, action: &LocalAction) -> bool;
    fn cancel(&mut self, action: &LocalAction);
}
pub struct LocalPrompt<'a> {
    pub connection: &'a AuthorityConnection,
    pub viewer: Viewer<'a>,
    pub action: &'a LocalAction,
}
impl LocalPrompt<'_> {
    pub fn bound(&self, operation: Operation) -> bool {
        let a = self.action;
        let scope = self.viewer.scope;
        let params = json!({"profile":a.profile,"session_id":a.session});
        a.handle != 0
            && a.operation == operation
            && a.generation != 0
            && a.transport == self.viewer.transport
            && a.generation == scope.stream_generation
            && scope.profile == a.profile
            && scope.session == a.session
            && self.viewer.attached
            && self.viewer.respond
            && !self.connection.draining
            && self.connection.subject() == a.subject
            && self.connection.profile() == a.profile
            && self.connection.allows("session:approve")
            && self.connection.session(&params, "session:respond").is_ok()
    }
    pub(super) fn run(
        &self,
        host: &mut impl LocalPromptHost,
        operation: Operation,
        timeout_s: u64,
    ) -> Outcome {
        let action = self.action;
        if !self.bound(operation) || !host.live_local(action) || host.cancelled(action) {
            return Outcome::Unavailable;
        }
        let deadline = Instant::now() + Duration::from_secs(timeout_s);
        if !host.consume_approval(action) {
            return Outcome::Unavailable;
        }
        if !host.live_local(action) || host.cancelled(action) || Instant::now() >= deadline {
            host.cancel(action);
            return Outcome::Cancelled;
        }
        let verdict = host.prompt_locally(action, deadline);
        let outcome = if !host.live_local(action) || host.cancelled(action) {
            Outcome::Cancelled
        } else if Instant::now() >= deadline {
            Outcome::TimedOut
        } else {
            verdict
        };
        if outcome != Outcome::Completed {
            host.cancel(action)
        }
        outcome
    }
}
pub trait SecretPromptHost: LocalPromptHost {
    /// Compare the variable name with the approved local slot, including profile policy.
    fn allows_variable(&self, action: &LocalAction, name: &str) -> bool;
}
pub fn secret_prompt_scope(
    ctx: &LocalPrompt<'_>,
    host: &mut impl SecretPromptHost,
    name: &str,
) -> Value {
    if !valid_env_name(name)
        || !ctx.bound(Operation::StoreSecret)
        || !host.allows_variable(ctx.action, name)
    {
        return json!({"success":false,"skipped":true,"validated":false,"reason":"permission_denied"});
    }
    let outcome = ctx.run(host, Operation::StoreSecret, SECRET_TIMEOUT_S);
    match outcome {
        Outcome::Completed => {
            json!({"success":true,"skipped":false,"stored_as":name,"message":"Stored locally."})
        }
        _ => json!({"success":true,"skipped":true,"stored_as":name,"validated":false,
            "reason":if outcome==Outcome::TimedOut{"timeout"}else{"cancelled"},"message":"Secret setup skipped."}),
    }
}
