//! A schedule card is optional. Silence, ambiguous input and dismissal never authorize execution.
use super::prompt::{Answer, Prompt};
use serde_json::Value;

pub const SCHEDULE_PATTERN_KEY: &str = "cron_create";
pub const DISMISSED_BY_INPUT: &str = "the user sent a new message instead of answering";
pub const INPUT_CAME_FIRST: &str = "the user's next message was already waiting";
pub fn is_optional_card(data: &Value) -> bool {
    data["kind"] == "schedule" && data["pattern_key"] == SCHEDULE_PATTERN_KEY
}
pub struct Card {
    pub data: Value,
    pub name_required: bool,
}
impl Card {
    fn id(&self) -> Option<&str> {
        self.data["request_id"].as_str().filter(|s| !s.is_empty())
    }
}
pub fn pending_gateway_approvals(queue: &[Card], ids: &[String]) -> Vec<Value> {
    ids.iter()
        .filter_map(|id| {
            queue
                .iter()
                .find(|c| c.id() == Some(id.as_str()))
                .map(|c| c.data.clone())
        })
        .collect()
}
pub fn has_required_approval(queue: &[Card]) -> bool {
    queue.iter().any(|c| !is_optional_card(&c.data))
}
pub fn dismiss_optional_cards(
    queue: &[Card],
    ids: Option<&[String]>,
    cause: &str,
    mut withdraw: impl FnMut(&str, &str) -> bool,
) -> usize {
    queue
        .iter()
        .filter(|c| is_optional_card(&c.data))
        .filter_map(Card::id)
        .filter(|id| {
            ids.is_none_or(|list| list.iter().any(|s| s.as_str() == *id)) && withdraw(id, cause)
        })
        .count()
}
/// Queue belongs to exactly one session. None requires the user to name a target.
pub fn typed_answer_targets(
    queue: &[Card],
    target: Option<&str>,
    resolve_all: bool,
    approve: bool,
) -> Option<Vec<String>> {
    let optional = queue.iter().any(|c| is_optional_card(&c.data));
    let required = has_required_approval(queue);
    let named = queue
        .iter()
        .any(|c| is_optional_card(&c.data) && c.name_required);
    if target.is_none() && approve && optional && (required || named) {
        return None;
    }
    let mut out = Vec::new();
    for c in queue {
        let is_job = is_optional_card(&c.data);
        let take = match target {
            Some("jobs") => is_job || c.data["jobs"].as_array().is_some_and(|j| !j.is_empty()),
            Some("command") => !is_job,
            Some(_) => return None,
            None => is_job != required,
        };
        if take {
            out.push(c.id()?.to_owned());
            if !resolve_all {
                break;
            }
        }
    }
    Some(out)
}
pub fn schedule_card_skip_reason(
    platform: &str,
    source: &str,
    unattended: bool,
    already_allowed: bool,
    live: bool,
    answerable: bool,
) -> Option<&'static str> {
    if matches!(platform, "cron" | "batch")
        || matches!(source, "kanban" | "oneshot")
        || unattended
        || (live && !answerable)
    {
        Some("nobody can answer an approval here")
    } else if already_allowed {
        Some("the user already allowed new jobs")
    } else {
        None
    }
}
pub fn ask_schedule_card(
    prompt: &Prompt<'_>,
    jobs: &[Value],
    once_only: bool,
    ask: impl FnOnce(&Prompt<'_>, &[Value]) -> Answer,
) -> Answer {
    let request = Prompt {
        allow_session: !once_only && prompt.allow_session,
        allow_permanent: !once_only && prompt.allow_permanent,
        ..*prompt
    };
    if request.session_key.trim().is_empty() || request.timeout.is_zero() {
        return Answer::Unavailable;
    }
    ask(&request, jobs).limited(request.allow_session, request.allow_permanent)
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        kind || "",
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Data {
        pattern_key,
    }
}
