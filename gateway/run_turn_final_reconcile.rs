//! Preview reconciliation produces explicit edit/resume steps. No automatic transport.
use super::{
    dead_targets::refused_for_good,
    delivery_ledger::{flood_wait_seconds, is_flood_error},
    turn_context::TurnContext,
};
use serde_json::{json, Value};
use std::time::{Duration, Instant};
pub const MAX_FLOOD_WAITS: usize = 2;
pub const INLINE_WAIT_CAP_SECS: f64 = 60.0;
pub fn flood_wait(result: &Value, can_resume: bool) -> Option<f64> {
    if refused_for_good(result) {
        return None;
    }
    let wait = result["retry_after"].as_f64().filter(|v| v.is_finite());
    if can_resume {
        if let Some(t) = wait {
            return Some(t.max(0.0));
        }
    }
    let error = result["error"].as_str().unwrap_or("");
    if !is_flood_error(error) {
        return None;
    }
    Some(
        wait.filter(|t| *t > 0.0)
            .unwrap_or_else(|| flood_wait_seconds(error)),
    )
}
pub fn edit_carries_whole(
    content: &str,
    formatted: Option<&str>,
    limit: usize,
    splits: bool,
    length: impl Fn(&str) -> usize,
) -> bool {
    splits || (length(content) <= limit && formatted.is_none_or(|s| length(s) <= limit))
}
pub fn owns_reconcilable_preview(
    consumer: &Value,
    adapter_present: bool,
    carries_whole: bool,
) -> bool {
    adapter_present
        && carries_whole
        && consumer["message_id"]
            .as_str()
            .is_some_and(|s| !s.is_empty() && s != "__no_edit__")
        && ![
            "_turn_split_delivery",
            "_use_native_streaming",
            "_delivery_ambiguous",
            "delivery_uncertain",
            "_preview_uncertain",
            "_delivery_refused",
            "_egress_declined",
        ]
        .iter()
        .any(|&k| consumer[k] == true)
}
#[derive(Debug, PartialEq)]
pub enum EditStep {
    Edit(Value),
    ResumePartial(Value),
    Wait(Duration),
    Pending,
    TurnReplaced,
    Delivered,
    Failed(Value),
}
pub struct PreviewEdit {
    key: String,
    generation: i64,
    kwargs: Value,
    waits: usize,
    due: Option<Instant>,
    partial: Option<Value>,
    pending: bool,
    done: bool,
}
pub fn edit_preview_to_final(
    ctx: &TurnContext,
    chat_id: &str,
    message_id: &str,
    content: &str,
    metadata: Option<&Value>,
) -> Option<PreviewEdit> {
    if !ctx.still_current()
        || chat_id.is_empty()
        || message_id.is_empty()
        || message_id == "__no_edit__"
    {
        return None;
    }
    let mut kwargs =
        json!({"chat_id":chat_id,"message_id":message_id,"content":content,"finalize":true});
    if let Some(m) = metadata.filter(|v| v.is_object()) {
        kwargs["metadata"] = m.clone()
    }
    Some(PreviewEdit {
        key: ctx.session_key().into(),
        generation: ctx.generation(),
        kwargs,
        waits: 0,
        due: None,
        partial: None,
        pending: false,
        done: false,
    })
}
impl PreviewEdit {
    fn current(&self, ctx: &TurnContext) -> bool {
        ctx.generation() == self.generation && ctx.session_key() == self.key && ctx.still_current()
    }
    pub fn next_step(&mut self, ctx: &TurnContext, now: Instant) -> EditStep {
        if !self.current(ctx) {
            self.done = true;
            return EditStep::TurnReplaced;
        }
        if self.done || self.pending {
            return EditStep::Pending;
        }
        if let Some(t) = self.due {
            if t > now {
                return EditStep::Wait(t - now);
            }
        }
        self.pending = true;
        match self.partial.take() {
            Some(result) => EditStep::ResumePartial(
                json!({"chat_id":self.kwargs["chat_id"],"result":result,"metadata":self.kwargs["metadata"],"reply_to":null}),
            ),
            None => EditStep::Edit(self.kwargs.clone()),
        }
    }
    pub fn edit_streamed_message(
        &mut self,
        ctx: &TurnContext,
        now: Instant,
        receipt: Value,
        can_resume: bool,
        response: &mut Value,
    ) -> EditStep {
        if !self.current(ctx) {
            self.done = true;
            return EditStep::TurnReplaced;
        }
        if self.done || !self.pending {
            return EditStep::Pending;
        }
        self.pending = false;
        self.done = true;
        if receipt["success"] == true {
            if response.is_object() {
                response["already_sent"] = json!(true)
            }
            return EditStep::Delivered;
        }
        let partial = receipt["raw_response"]["partial_overflow"] == true;
        if self.waits >= MAX_FLOOD_WAITS || (partial && !can_resume) {
            return EditStep::Failed(receipt);
        }
        let Some(wait) = flood_wait(&receipt, can_resume).filter(|s| *s <= INLINE_WAIT_CAP_SECS)
        else {
            return EditStep::Failed(receipt);
        };
        self.waits += 1;
        self.done = false;
        let delay = Duration::from_secs_f64(wait + 1.0);
        self.due = Some(now + delay);
        if partial {
            self.partial = Some(receipt)
        }
        EditStep::Wait(delay)
    }
}

pub const FLOOD_WAIT_SLACK_SECS: f64 = 1.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Raw {
        partial_overflow,
    }
}

crate::native::inputs::required! {
    Response {
        already_sent,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Params {
        metadata ["metadata"],
    }
}

crate::native::inputs::assign! {
    Kwargs {
        set_metadata ["metadata"],
    }
    Response {
        set_already_sent ["already_sent"] => true,
    }
}
