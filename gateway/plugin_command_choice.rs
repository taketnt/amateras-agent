//! Bind one question to a specific sender or viewer incarnation.
use super::{
    approval_actor::{Actor, Authority},
    platform_registry::core_ships_platform,
    run_turn_runner_clarify_delivery::{ClarifyDelivery, ClarifyTransport},
    session_clarify_batch::Batch,
    session_server_requests::{ask_viewer_result, RequestStream, Scope, ServerRequests},
};
use crate::approval::human_input_hooks::ClarifyQuestion;
use serde_json::{json, Value};
use std::{collections::HashSet, sync::Mutex, time::Duration};

pub fn chat_choices(already_bound: bool, source: &Value) -> bool {
    !already_bound
        && source["platform"]
            .as_str()
            .is_some_and(|p| p != "api_server" && core_ships_platform(p))
}
pub struct Choice<'a> {
    pub question: &'a str,
    pub labels: &'a [String],
    pub id: &'a str,
}
impl Choice<'_> {
    pub fn valid(&self) -> bool {
        !self.id.trim().is_empty()
            && !self.question.trim().is_empty()
            && !self.labels.is_empty()
            && self.labels.iter().all(|s| !s.trim().is_empty())
            && self.labels.iter().collect::<HashSet<_>>().len() == self.labels.len()
    }
    fn answer(&self, text: &str) -> Option<String> {
        self.labels
            .iter()
            .find(|label| label.as_str() == text)
            .cloned()
    }
    /// Explicit host invocation only. The delivery helper owns withdrawal, timeout and text fallback.
    pub fn ask_chat(
        &self,
        delivery: &ClarifyDelivery<'_>,
        actor: &Actor,
        transport: &mut impl ClarifyTransport,
        redact: impl Fn(&str) -> String,
        retire: impl FnOnce(&str),
    ) -> Option<String> {
        if !self.valid()
            || !chat_choices(false, &delivery.ctx.source)
            || !delivery.ctx.still_current()
        {
            return None;
        }
        let q = ClarifyQuestion {
            id: self.id.into(),
            question: self.question.into(),
            choices: self.labels.to_vec(),
            multi_select: false,
        };
        let result =
            delivery.send_then_wait(q, Authority::requester_only(actor), transport, redact);
        if let Ok((answer, true)) = result {
            return self.answer(&answer);
        }
        retire(self.id);
        None
    }
    pub fn viewer_choices(&self, owner: Option<&str>) -> Option<Value> {
        if !self.valid() {
            return None;
        }
        let mut params = json!({"questions":[{"qid":"q0","question":self.question,"choices":self.labels,"multi_select":false}]});
        if let Some(name) = owner.filter(|v| !v.is_empty()) {
            params["owner"] = json!(name)
        }
        Some(params)
    }
    pub fn ask_viewers(
        &self,
        requests: &Mutex<ServerRequests>,
        scope: &Scope,
        stream: &impl RequestStream,
        timeout: Option<Duration>,
    ) -> Option<String> {
        let params = self.viewer_choices(None)?;
        let batch = Batch::new(params["questions"].as_array()?).ok()?;
        let result = ask_viewer_result(requests, scope, self.id, &batch, stream, timeout)?;
        if result["outcome"] != "submitted" {
            return None;
        }
        self.answer(result["answers"]["q0"].as_str()?)
    }
}
