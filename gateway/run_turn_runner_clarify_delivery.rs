//! A missing acknowledgement is not proof that delivery failed.
use super::{
    approval_actor::Authority,
    bot_peer_notices::automatic_notices_allowed,
    session_contract::AuthorityRefusal,
    session_controls::{invalid, ControlResult},
    session_pending_controls::PendingControls,
    turn_context::TurnContext,
};
use crate::approval::{
    clarify_gateway::{ClarifyGateway, CANCELLED},
    human_input_hooks::ClarifyQuestion,
};
use serde_json::{json, Value};
use std::time::{Duration, Instant};

pub const UNDELIVERED: &str = "[clarify prompt could not be delivered]";
pub const UNDELIVERED_DECLINED: &str =
    "[clarify prompt could not be delivered: destination refused]";
pub const UNDELIVERED_NO_SURFACE: &str = "[clarify prompt could not be delivered: no chat surface]";
pub const SEND_ACK_WINDOW: Duration = Duration::from_secs(15);
pub const WITHDRAWN: &str = "clarify_withdrawn";
pub fn withdrawn_result() -> Value {
    json!({"success":false,"error":"clarify prompt withdrawn before posting","raw_response":{"clarify_withdrawn":true}})
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Sent,
    Failed,
    Declined,
    Ambiguous,
    Withdrawn,
    NoSurface,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    Card,
    Text,
}
fn abort_for_outcome(outcome: Outcome) -> Option<&'static str> {
    match outcome {
        Outcome::Declined => Some(UNDELIVERED_DECLINED),
        Outcome::Failed => Some(UNDELIVERED),
        Outcome::Withdrawn => Some(CANCELLED),
        Outcome::NoSurface => Some(UNDELIVERED_NO_SURFACE),
        Outcome::Sent | Outcome::Ambiguous => None,
    }
}
pub fn clarify_card_still_wanted(ctx: &TurnContext, gateway: &ClarifyGateway, id: &str) -> bool {
    ctx.still_current()
        && gateway
            .get_pending(id)
            .is_some_and(|entry| entry.session_key == ctx.session_key())
}
pub fn clarify_context_sink(
    ctx: &TurnContext,
    local_viewer: bool,
    already_streamed: bool,
    text: &str,
    send: impl FnOnce(&str, Duration) -> bool,
) -> bool {
    if local_viewer
        || already_streamed
        || text.trim().is_empty()
        || ctx.status_adapter().is_none()
        || !ctx.still_current()
        || !automatic_notices_allowed(&ctx.source)
    {
        return false;
    }
    send(text, SEND_ACK_WINDOW)
}
pub fn await_clarify_context(started: Instant, wait: impl FnOnce(Duration) -> bool) -> bool {
    let left = SEND_ACK_WINDOW.saturating_sub(started.elapsed());
    !left.is_zero() && wait(left)
}
/// Called on the owner loop after the adapter has confirmed posting.
pub fn deliver_clarify(
    ctx: &TurnContext,
    controls: &mut PendingControls,
    question: &ClarifyQuestion,
    timeout: Duration,
    now: f64,
    redact: impl Fn(&str) -> String,
) -> ControlResult {
    if !ctx.still_current() {
        return Err(AuthorityRefusal::new("stale_generation"));
    }
    let entry = json!({"clarify_id":question.id,"question":question.question,"choices":question.choices,
        "multi_select":question.multi_select&&!question.choices.is_empty()});
    let p = controls.register_clarify(
        &entry,
        (!timeout.is_zero()).then_some(timeout.as_secs_f64()),
        now,
        redact,
    )?;
    if p["execution_generation"] != ctx.generation() || !ctx.still_current() {
        controls.snapshot(now, |id| id != question.id)?;
        return Err(AuthorityRefusal::new("stale_generation"));
    }
    Ok(p)
}
pub trait ClarifyTransport {
    /// Must honor the acknowledgement window and destination restrictions.
    fn send(&mut self, surface: Surface, payload: &Value, window: Duration) -> Outcome;
    /// A delayed acknowledgement can update the initial result, never resubmit it.
    fn poll(&mut self, surface: Surface) -> Option<Outcome>;
    fn posted(&mut self, question: &ClarifyQuestion, remaining: Duration) -> ControlResult<()>;
    fn heartbeat(&mut self) {}
}
pub struct ClarifyDelivery<'a> {
    pub ctx: &'a TurnContext,
    pub gateway: &'a ClarifyGateway,
    pub timeout: Duration,
    pub allow_text_fallback: bool,
}
impl ClarifyDelivery<'_> {
    /// Run on a turn worker. Dropping the waiter removes only its own token,
    /// leaving simultaneous questions and later generations untouched.
    pub fn send_then_wait(
        &self,
        question: ClarifyQuestion,
        authority: Authority,
        host: &mut impl ClarifyTransport,
        redact: impl Fn(&str) -> String,
    ) -> ControlResult<(String, bool)> {
        if !self.ctx.still_current() {
            return Ok((CANCELLED.into(), false));
        }
        if question.id.trim().is_empty() || question.question.trim().is_empty() {
            return Err(invalid());
        }
        let started = Instant::now();
        let key = self.ctx.session_key();
        let waiter = self
            .gateway
            .register(key, question.clone(), authority, self.timeout)
            .map_err(AuthorityRefusal::new)?;
        let payload = json!({"clarify_id":question.id,"question":redact(&question.question),
            "choices":question.choices.iter().map(|s|redact(s)).collect::<Vec<_>>(),
            "multi_select":question.multi_select&&!question.choices.is_empty(),
            "session_id":self.ctx.session_id(),"execution_generation":self.ctx.generation(),
            "metadata":{"is_approval_prompt":true}});
        if payload["question"]
            .as_str()
            .is_none_or(|s| s.trim().is_empty())
        {
            return Ok((UNDELIVERED.into(), false));
        }
        let remaining = || {
            if self.timeout.is_zero() {
                Duration::MAX
            } else {
                self.timeout.saturating_sub(started.elapsed())
            }
        };
        let wanted = || clarify_card_still_wanted(self.ctx, self.gateway, &question.id);
        if !wanted() {
            return Ok((CANCELLED.into(), false));
        }
        let mut surface = Surface::Card;
        let mut outcome = host.send(surface, &payload, SEND_ACK_WINDOW.min(remaining()));
        let mut aborted = None;
        let mut posted = false;
        let update = |host: &mut dyn ClarifyTransport,
                      surface: &mut Surface,
                      outcome: &mut Outcome,
                      posted: &mut bool|
         -> ControlResult<Option<&'static str>> {
            if *outcome == Outcome::Failed
                && *surface == Surface::Card
                && self.allow_text_fallback
                && wanted()
                && !remaining().is_zero()
            {
                *surface = Surface::Text;
                *outcome = host.send(*surface, &payload, SEND_ACK_WINDOW.min(remaining()));
            }
            if *outcome == Outcome::Sent && !*posted && wanted() && !remaining().is_zero() {
                host.posted(
                    &question,
                    if self.timeout.is_zero() {
                        Duration::ZERO
                    } else {
                        remaining()
                    },
                )?;
                *posted = true;
            }
            Ok(abort_for_outcome(*outcome))
        };
        if let Some(reason) = update(host, &mut surface, &mut outcome, &mut posted)? {
            return Ok((reason.into(), false));
        }
        let mut error = None;
        let answer = waiter.wait_for_response(
            || {
                if !self.ctx.still_current() {
                    return true;
                }
                if outcome == Outcome::Ambiguous {
                    if let Some(late) = host.poll(surface) {
                        outcome = late;
                        match update(host, &mut surface, &mut outcome, &mut posted) {
                            Ok(reason) => aborted = reason,
                            Err(e) => {
                                error = Some(e);
                                return true;
                            }
                        }
                    }
                }
                host.heartbeat();
                aborted.is_some()
            },
            || {},
        );
        if let Some(err) = error {
            return Err(err);
        }
        if let Some(reason) = aborted {
            return Ok((reason.into(), false));
        }
        if !self.ctx.still_current() {
            return Ok((CANCELLED.into(), false));
        }
        match answer {
            Some(v) if v == CANCELLED => Ok((v, false)),
            Some(v) if !v.is_empty() => Ok((v, true)),
            _ => Ok((
                format!(
                    "[user did not respond within {}m]",
                    self.timeout.as_secs() / 60
                ),
                false,
            )),
        }
    }
}

crate::native::inputs::edits! {
    SendKwargs {
        pop_metadata remove ["metadata"] => null,
    }
}
