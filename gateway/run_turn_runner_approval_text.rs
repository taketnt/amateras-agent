//! Build an approval fallback and bind the actual displayed choices to the request.
use super::{
    platforms::{
        base_chunking::fitting_prefix,
        base_exec_approval::{
            approval_kind_of, code_fence, fit_fenced, format_approval_window, is_schedule_kind,
            with_why, ApprovalKind, DeliveryLimits,
        },
    },
    session_controls::{invalid, text, ControlResult},
};
use crate::approval::gate::Choice;
use serde_json::Value;

pub fn kind_and_body<'a>(
    data: &Value,
    command: &'a str,
    description: &'a str,
) -> (ApprovalKind, &'a str) {
    let kind = approval_kind_of(data);
    (
        kind,
        if is_schedule_kind(kind) {
            description
        } else {
            command
        },
    )
}
pub struct ApprovalText {
    session: String,
    request: String,
    generation: i64,
    body: String,
    choices: Vec<Choice>,
}
impl ApprovalText {
    pub fn text(&self) -> &str {
        &self.body
    }
    pub fn choices(&self) -> &[Choice] {
        &self.choices
    }
    pub fn deny_only(&self) -> bool {
        self.choices == [Choice::Deny]
    }
    pub fn matches(&self, route: &str, request: &str, generation: i64) -> bool {
        self.session == route && self.request == request && self.generation == generation
    }
    /// A truncated preview can never authorize a command, even through a typed reply.
    pub fn resolve(&self, route: &str, request: &str, generation: i64, answer: Choice) -> Choice {
        if self.matches(route, request, generation) && self.choices.contains(&answer) {
            answer
        } else {
            Choice::Deny
        }
    }
}
pub struct TextOptions<'a> {
    pub limits: DeliveryLimits<'a>,
    pub splits_long_messages: bool,
    pub prefix: &'a str,
    pub audience: &'a str,
    pub timeout_s: u64,
}
impl TextOptions<'_> {
    fn fits(&self, body: &str) -> bool {
        if self.splits_long_messages {
            !self.limits.send_cannot_prove_whole(body)
        } else {
            (self.limits.measure)(&(self.limits.format)(body)) <= self.limits.max_length
        }
    }
}
/// The caller supplies already-redacted display fields. If redaction hides the
/// operation, set whole=false and the result is restricted to denial.
pub fn approval_text_prompt(
    data: &Value,
    session_key: &str,
    generation: i64,
    options: &TextOptions<'_>,
    whole: bool,
) -> ControlResult<ApprovalText> {
    let request = text(&data["request_id"])?;
    if session_key.is_empty()
        || generation < 1
        || options.timeout_s == 0
        || options.limits.max_length == 0
    {
        return Err(invalid());
    }
    let description = data["description"].as_str().unwrap_or_default();
    let (kind, command) = kind_and_body(
        data,
        data["command"].as_str().unwrap_or_default(),
        description,
    );
    let schedule = is_schedule_kind(kind);
    let smart = data
        .get("smart_denied")
        .is_some_and(|v| v.as_bool() != Some(false));
    let heading = if smart {
        "Approval required after policy review"
    } else {
        match kind {
            ApprovalKind::Command => "Command approval",
            ApprovalKind::FileWrite => "File write approval",
            ApprovalKind::Schedule => "Schedule approval",
            ApprovalKind::ScheduleEdit => "Schedule change approval",
            ApprovalKind::ScheduleBatch => "Multiple schedules require approval",
        }
    };
    let prefix = options.prefix;
    let mut choices = vec![(Choice::Once, format!("{prefix}approve"))];
    if !smart
        && data.get("edit").is_none()
        && data
            .get("allow_session")
            .is_none_or(|v| v.as_bool() == Some(true))
    {
        choices.push((Choice::Session, format!("{prefix}approve session")));
        if data
            .get("allow_permanent")
            .is_none_or(|v| v.as_bool() == Some(true))
        {
            choices.push((Choice::Always, format!("{prefix}approve always")));
        }
    }
    choices.push((Choice::Deny, format!("{prefix}deny")));
    let instructions = choices
        .iter()
        .map(|(_, s)| s.as_str())
        .collect::<Vec<_>>()
        .join(" / ");
    let audience = if options.audience.is_empty() {
        String::new()
    } else {
        format!("\n{}", options.audience)
    };
    let deadline = format!("Expires in {}", format_approval_window(options.timeout_s));
    let prompt = |reason: &str, actions: &str, notice: &str, shown: &str, fence: &str| {
        let reason = if schedule || reason.is_empty() {
            String::new()
        } else {
            format!("\n\nReason: {reason}")
        };
        format!("⚠️ **{heading}**\n\n{actions}\n{notice}{deadline}{audience}{reason}\n{fence}\n{shown}\n{fence}")
    };
    let result = |body: String, choices: Vec<Choice>| ApprovalText {
        session: session_key.into(),
        request: request.into(),
        generation,
        body,
        choices,
    };
    let fence = code_fence(command);
    if whole && !command.trim().is_empty() {
        let why = data["why"].as_str().unwrap_or_default();
        for reason in [with_why(description, why), description.to_owned()] {
            let body = prompt(&reason, &instructions, "", command, &fence);
            if options.fits(&body) {
                return Ok(result(body, choices.iter().map(|(c, _)| *c).collect()));
            }
        }
    }
    let deny = format!("{prefix}deny");
    let body = prompt(
        description,
        &deny,
        "Only denial is available.\n",
        command,
        &fence,
    );
    if options.fits(&body) {
        return Ok(result(body, vec![Choice::Deny]));
    }
    let notice = format!(
        "Incomplete preview ({} characters). Deny only.\n",
        command.chars().count()
    );
    let measure = options.limits.measure;
    let (shown, fence) = fit_fenced(command, |n| {
        let frame = prompt("", &deny, &notice, "", &"\x60".repeat(n));
        let budget = options
            .limits
            .max_length
            .saturating_sub(measure(&frame))
            .saturating_sub(measure("..."));
        command[..fitting_prefix(command, budget, measure)].to_owned()
    });
    let mut body = prompt("", &deny, &notice, &format!("{shown}..."), &fence);
    if !options.fits(&body) {
        body = format!("Incomplete approval request. {deny}")
    }
    if !options.fits(&body) {
        return Err(invalid());
    }
    Ok(result(body, vec![Choice::Deny]))
}
