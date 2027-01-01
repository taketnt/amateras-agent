//! Host-provided observers see redacted questions, never raw answers.
use serde_json::{json, Value};
use std::panic::{catch_unwind, AssertUnwindSafe};

#[derive(Clone)]
pub struct ClarifyQuestion {
    pub id: String,
    pub question: String,
    pub choices: Vec<String>,
    pub multi_select: bool,
}
pub trait InputHooks {
    fn redact(&self, _text: &str) -> Option<String> {
        None
    }
    fn fire(&self, event: &str, payload: &Value);
}
fn display(h: &dyn InputHooks, s: &str) -> String {
    catch_unwind(AssertUnwindSafe(|| h.redact(s)))
        .ok()
        .flatten()
        .unwrap_or_default()
}
fn fire(h: &dyn InputHooks, event: &str, payload: &Value) {
    let _ = catch_unwind(AssertUnwindSafe(|| h.fire(event, payload)));
}
impl ClarifyQuestion {
    pub fn view(&self, h: &dyn InputHooks) -> Value {
        let choices: Vec<_> = self.choices.iter().map(|s| display(h, s)).collect();
        json!({"id":self.id,"question":display(h,&self.question),"choices":choices,"multi_select":self.multi_select})
    }
}
pub struct Identity<'a> {
    pub session_id: &'a str,
    pub session_key: &'a str,
    pub platform: &'a str,
}
pub struct HumanInputRequest<'a> {
    hooks: &'a dyn InputHooks,
    payload: Value,
    pub outcome: &'static str,
}
impl HumanInputRequest<'_> {
    pub fn request_id(&self) -> &str {
        self.payload["request_id"].as_str().unwrap_or_default()
    }
}
impl Drop for HumanInputRequest<'_> {
    fn drop(&mut self) {
        self.payload["outcome"] = json!(if self.outcome.is_empty() {
            "error"
        } else {
            self.outcome
        });
        fire(self.hooks, "on_human_input_resolved", &self.payload);
    }
}
#[must_use]
pub fn human_input_request<'a>(
    hooks: &'a dyn InputHooks,
    identity: &Identity<'_>,
    kind: &str,
    prompt: &str,
    questions: &[ClarifyQuestion],
) -> HumanInputRequest<'a> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let id = format!(
        "{:016x}{:016x}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    );
    let mut payload = json!({"kind":kind,"request_id":id,"prompt":display(hooks,prompt),
        "session_id":identity.session_id,"session_key":identity.session_key,"platform":identity.platform});
    if !questions.is_empty() {
        payload["questions"] = json!(questions.iter().map(|q| q.view(hooks)).collect::<Vec<_>>());
    }
    fire(hooks, "on_human_input_request", &payload);
    HumanInputRequest {
        hooks,
        payload,
        outcome: "error",
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("AMATERAS_PLATFORM", InputType::Text, None)]
};

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    ClarifyQuestion {
        id,
        question,
        choices,
        multi_select,
    }
}

crate::native::inputs::required! {
    Payload {
        request_id,
    }
}

crate::native::inputs::assign! {
    Payload {
        set_questions ["questions"],
        set_session_key ["session_key"],
    }
}
