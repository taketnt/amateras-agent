//! Approval surfaces. Answers originate only from a trusted host UI or an authenticated gateway.
use super::{gate::Choice, gateway_wait::Pending, human_wait::HumanWait};
use crate::gateway::approval_actor::{Actor, Authority};
use std::{
    sync::mpsc::{Receiver, RecvTimeoutError},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Answer {
    Decision(Choice),
    Timeout,
    Cancelled,
    Unavailable,
    Failed,
}
impl Answer {
    pub fn gate_choice(self) -> Choice {
        if let Self::Decision(c) = self {
            c
        } else {
            Choice::Deny
        }
    }
    pub fn limited(self, session: bool, permanent: bool) -> Self {
        match self {
            Self::Decision(Choice::Session) if !session => Self::Decision(Choice::Deny),
            Self::Decision(Choice::Always) if !session || !permanent => {
                Self::Decision(Choice::Deny)
            }
            _ => self,
        }
    }
}
pub fn parse_cli(raw: &str, allow_session: bool, allow_permanent: bool) -> Choice {
    match raw.trim().to_lowercase().as_str() {
        "o" | "once" => Choice::Once,
        "s" | "session" if allow_session => Choice::Session,
        "a" | "always" if allow_session && allow_permanent => Choice::Always,
        _ => Choice::Deny,
    }
}
pub struct Prompt<'a> {
    pub session_key: &'a str,
    pub display_command: &'a str,
    pub display_description: &'a str,
    pub allow_session: bool,
    pub allow_permanent: bool,
    pub timeout: Duration,
}
/// Supply only redacted display strings. The gate retains the original operation identity.
pub trait Transport {
    fn ask(&mut self, prompt: &Prompt<'_>) -> Answer;
}
pub fn prompt_dangerous_approval(
    prompt: &Prompt<'_>,
    wait: &HumanWait,
    selected: Option<&mut dyn Transport>,
    builtin: Option<&mut dyn Transport>,
    explicit_fallback: bool,
) -> Answer {
    if prompt.session_key.trim().is_empty() || prompt.display_command.trim().is_empty() {
        return Answer::Unavailable;
    }
    let Some(deadline) = Instant::now().checked_add(prompt.timeout) else {
        return Answer::Failed;
    };
    if prompt.timeout.is_zero() {
        return Answer::Timeout;
    }
    use crate::agent::redact_approval_display::sanitize_command_for_display;
    let command = sanitize_command_for_display(prompt.display_command, false);
    let description = sanitize_command_for_display(prompt.display_description, true);
    let prompt = &Prompt {
        display_command: &command,
        display_description: &description,
        ..*prompt
    };
    let _window = wait.human_wait_window(prompt.session_key);
    let use_builtin = selected.is_none() || explicit_fallback;
    let mut attempt = match selected {
        Some(t) => t.ask(prompt),
        None => Answer::Unavailable,
    };
    if attempt == Answer::Unavailable && use_builtin {
        if let Some(t) = builtin {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Answer::Timeout;
            }
            let retry = Prompt {
                timeout: remaining,
                ..*prompt
            };
            attempt = t.ask(&retry);
        }
    }
    if Instant::now() >= deadline {
        Answer::Timeout
    } else {
        attempt.limited(prompt.allow_session, prompt.allow_permanent)
    }
}
pub struct GatewayReply {
    pending: Pending,
    session: bool,
    permanent: bool,
}
impl GatewayReply {
    pub fn resolve(&mut self, actor: &Actor, choice: Choice) -> Result<bool, &'static str> {
        if Answer::Decision(choice).limited(self.session, self.permanent)
            != Answer::Decision(choice)
        {
            return Err("choice out of scope");
        }
        self.pending.resolve(actor, choice)
    }
}
pub fn await_gateway_decision(
    prompt: &Prompt<'_>,
    authority: Authority,
    notify: impl FnOnce(GatewayReply) -> bool,
) -> Answer {
    let Some(deadline) = Instant::now().checked_add(prompt.timeout) else {
        return Answer::Failed;
    };
    if prompt.timeout.is_zero() {
        return Answer::Timeout;
    }
    if prompt.session_key.trim().is_empty() || prompt.display_command.trim().is_empty() {
        return Answer::Unavailable;
    }
    let (pending, rx) = Pending::start(prompt.timeout, authority);
    if !notify(GatewayReply {
        pending,
        session: prompt.allow_session,
        permanent: prompt.allow_permanent,
    }) {
        return Answer::Unavailable;
    }
    receive(rx, deadline)
}
fn receive(rx: Receiver<Choice>, deadline: Instant) -> Answer {
    match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        Ok(c) if Instant::now() < deadline => Answer::Decision(c),
        Err(RecvTimeoutError::Disconnected) => Answer::Cancelled,
        _ => Answer::Timeout,
    }
}
/// The host persists a scoped decision through its gate, never using the displayed message as a key.
pub fn request_elicitation_consent(
    interactive: bool,
    remember_key: Option<&str>,
    ask: impl FnOnce(bool) -> Answer,
    remember: impl FnOnce(&str, Choice),
) -> &'static str {
    if !interactive {
        return "decline";
    }
    let scope = remember_key.filter(|k| !k.trim().is_empty());
    match ask(scope.is_some()).limited(scope.is_some(), scope.is_some()) {
        Answer::Decision(Choice::Once) => "accept",
        Answer::Decision(c @ (Choice::Session | Choice::Always)) => {
            if let Some(k) = scope {
                remember(k, c);
                "accept"
            } else {
                "decline"
            }
        }
        Answer::Cancelled | Answer::Timeout => "cancel",
        _ => "decline",
    }
}

pub fn lookup_cli_choice_i18n(key: &str) -> Option<&'static str> {
    match key {
        "once" => Some("approval.allowed_once"),
        "session" => Some("approval.allowed_session"),
        "always" => Some("approval.allowed_always"),
        "deny" => Some("approval.denied"),
        _ => None,
    }
}

pub fn lookup_header_keys(key: &str) -> Option<&'static str> {
    match key {
        "schedule" => Some("schedule"),
        "schedule_edit" => Some("schedule_edit"),
        _ => None,
    }
}

crate::native::inputs::required! {
    Result {
        choice,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Decision {
        resolved_or_cancelled ["resolved", "cancelled"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Attempt {
        choice,
        failure,
        fallback,
        name,
        selected,
    }
    Decision {
        cancelled,
        choice,
        notify_failed,
        resolved,
    }
}

crate::native::inputs::assign! {
    Result {
        set_choice ["choice"],
    }
}

crate::native::inputs::checks! {
    Attempt {
        fallback_is_builtin ["fallback"] eq => "builtin",
        has_selected ["selected"] truthy,
    }
    Decision {
        has_cancelled ["cancelled"] truthy,
        has_notify_failed ["notify_failed"] truthy,
        has_resolved ["resolved"] truthy,
    }
}
