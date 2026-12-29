//! Delivery through the authenticated turn adapter only. No automatic connection or fallback endpoint.
use super::{
    bot_peer_notices::automatic_notices_allowed,
    run_turn_runner_approval_text::{approval_text_prompt, ApprovalText, TextOptions},
    session_context::NON_MESSAGING_SESSION_SURFACES,
    session_contract::AuthorityRefusal,
    session_controls::{denied, invalid, text, AuthorityConnection, ControlResult},
    session_pending_controls::{PendingControls, Response},
    turn_context::TurnContext,
};
use crate::approval::gate::Choice;
use serde_json::{json, Value};
use std::sync::Arc;

pub struct ApprovalTransport {
    origin: Arc<TurnContext>,
    background: bool,
    refused: bool,
}
pub fn approval_transport(origin: Arc<TurnContext>, local_viewer: bool) -> ApprovalTransport {
    let platform = origin.source["platform"].as_str().unwrap_or_default();
    let background = !local_viewer
        && !NON_MESSAGING_SESSION_SURFACES.contains(&platform)
        && matches!(platform, "slack" | "teams" | "google_chat" | "line" | "a2a");
    ApprovalTransport {
        origin,
        background,
        refused: false,
    }
}
impl ApprovalTransport {
    pub fn notify(&self, prompt: &Value) -> ControlResult<()> {
        if !prompt.is_object() {
            return Err(invalid());
        }
        self.origin.status("approval.request", prompt)
    }
    pub fn background_notify(
        &mut self,
        prompt: &Value,
        route_current: impl FnOnce(&str, &str, i64) -> bool,
    ) -> ControlResult<()> {
        if !self.background
            || self.refused
            || !prompt.is_object()
            || !route_current(
                self.origin.session_key(),
                self.origin.session_id(),
                self.origin.generation(),
            )
        {
            return Err(denied());
        }
        let adapter = self
            .origin
            .status_adapter()
            .ok_or_else(|| AuthorityRefusal::new("no_chat_surface"))?;
        let result = adapter("approval.background", prompt);
        if result.is_err() {
            self.refused = true
        }
        result
    }
    pub fn tell(&self, message: &str, redact: impl FnOnce(&str) -> String) -> ControlResult<bool> {
        if self.refused || !self.background || !automatic_notices_allowed(&self.origin.source) {
            return Ok(false);
        }
        let Some(adapter) = self.origin.status_adapter() else {
            return Ok(false);
        };
        let message = redact(message);
        if message.trim().is_empty() {
            return Ok(false);
        }
        adapter(
            "approval.outcome",
            &json!({"text":message,"interim":true,"session_id":self.origin.session_id(),
            "execution_generation":self.origin.generation()}),
        )?;
        Ok(true)
    }
    pub fn after_reply(&self, register: impl FnOnce(&str, i64) -> bool) -> bool {
        self.background
            && !self.refused
            && !self.origin.session_key().is_empty()
            && self.origin.status_adapter().is_some()
            && register(self.origin.session_key(), self.origin.generation())
    }
    /// Bind the exact text sent to the response gate. Incomplete displays
    /// never create an approval-capable entry in the pending table.
    pub fn present_text(
        &self,
        controls: &mut PendingControls,
        data: &Value,
        options: &TextOptions<'_>,
        now: f64,
        redact: impl Fn(&Value) -> Value,
        restrict_to_deny: impl FnOnce(&str, &str, i64) -> ControlResult<()>,
    ) -> ControlResult<ApprovalText> {
        let ctx = &self.origin;
        if !ctx.still_current() {
            return Err(AuthorityRefusal::new("stale_generation"));
        }
        let id = text(&data["request_id"])?;
        let mut shown = data.clone();
        for key in ["command", "description", "why"] {
            if let Some(v) = data.get(key) {
                shown[key] = redact(v)
            }
        }
        let whole = shown["command"] == data["command"]
            && shown["description"] == data["description"]
            && data.get("file_diff").is_none()
            && data.get("jobs").is_none()
            && data.get("edit").is_none();
        let prompt =
            approval_text_prompt(&shown, ctx.session_key(), ctx.generation(), options, whole)?;
        let timeout = options.timeout_s as f64;
        if prompt.deny_only() {
            restrict_to_deny(ctx.session_key(), id, ctx.generation())?;
        } else {
            let mut request = data.clone();
            request["allow_session"] = json!(prompt.choices().contains(&Choice::Session));
            request["allow_permanent"] = json!(prompt.choices().contains(&Choice::Always));
            let registered = controls.register(&request, Some(timeout), now, redact)?;
            if registered["execution_generation"] != ctx.generation() {
                controls.snapshot(now, |key| key != id)?;
                return Err(AuthorityRefusal::new("stale_generation"));
            }
        }
        let wire = json!({"request_id":id,"session_id":ctx.session_id(),"execution_generation":ctx.generation(),
            "text":prompt.text(),"deny_only":prompt.deny_only(),"is_approval_prompt":true,"timeout_s":options.timeout_s});
        if let Err(err) = self.notify(&wire) {
            if !prompt.deny_only() {
                controls.snapshot(now, |key| key != id)?;
            }
            return Err(err);
        }
        Ok(prompt)
    }
    pub fn respond_text(
        &self,
        controls: &mut PendingControls,
        connection: &AuthorityConnection,
        prompt: &ApprovalText,
        params: &Value,
        now: f64,
        resolve: impl FnOnce(&str, &str, i64, &str, Choice, Option<Vec<i64>>) -> ControlResult<bool>,
    ) -> ControlResult {
        let ctx = &self.origin;
        let id = text(&params["prompt_id"])?;
        if !ctx.still_current()
            || params["session_id"] != ctx.session_id()
            || params["execution_generation"] != ctx.generation()
            || !prompt.matches(ctx.session_key(), id, ctx.generation())
        {
            return Err(denied());
        }
        if prompt.deny_only() {
            if params["choice"] != "deny"
                || connection.session(params, "session:approve")? != ctx.session_id()
            {
                return Err(denied());
            }
            let accepted = resolve(
                connection.subject(),
                ctx.session_id(),
                ctx.generation(),
                id,
                Choice::Deny,
                None,
            )?;
            return Ok(
                json!({"prompt_id":id,"status":if accepted{"resolved"}else{"already_resolved"}}),
            );
        }
        controls.respond(
            connection,
            "approval",
            params,
            now,
            |actor, sid, generation, request, answer| {
                let Response::Approval(choice, jobs) = answer else {
                    return Err(invalid());
                };
                if !ctx.still_current()
                    || sid != ctx.session_id()
                    || generation != ctx.generation()
                    || choice != prompt.resolve(ctx.session_key(), request, generation, choice)
                {
                    return Err(denied());
                }
                resolve(actor, sid, generation, request, choice, jobs)
            },
        )
    }
}
