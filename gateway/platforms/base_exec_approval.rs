//! Approval rendering and delivery proof. The host authenticates the actor,
//! checks expiry and resolves a single outstanding approval in the session.
use super::base_chunking::{chunk_markdown_message, fitting_prefix};
pub use crate::approval::context::{
    approval_timeout as approval_timeout_seconds, format_approval_window,
};
use crate::approval::gate::Choice;
use serde_json::Value;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalKind {
    Command,
    FileWrite,
    Schedule,
    ScheduleEdit,
    ScheduleBatch,
}
pub fn approval_kind_of(data: &Value) -> ApprovalKind {
    match data["kind"].as_str() {
        Some("schedule") if data["jobs"].as_array().is_some_and(|j| j.len() > 1) => {
            ApprovalKind::ScheduleBatch
        }
        Some("schedule") => ApprovalKind::Schedule,
        Some("schedule_edit") => ApprovalKind::ScheduleEdit,
        Some("schedule_batch") => ApprovalKind::ScheduleBatch,
        Some("file_write") => ApprovalKind::FileWrite,
        None | Some("")
            if matches!(
                data["pattern_key"].as_str(),
                Some("protected_instruction_file" | "ssh_config_write" | "shell_rc_write")
            ) =>
        {
            ApprovalKind::FileWrite
        }
        _ => ApprovalKind::Command,
    }
}
pub fn is_schedule_kind(kind: ApprovalKind) -> bool {
    matches!(
        kind,
        ApprovalKind::Schedule | ApprovalKind::ScheduleEdit | ApprovalKind::ScheduleBatch
    )
}
pub fn ea_key(key: &str, kind: ApprovalKind) -> String {
    if !is_schedule_kind(kind) {
        return key.into();
    }
    let Some((stem, leaf)) = key.rsplit_once('.') else {
        return key.into();
    };
    if !((stem == "gateway.exec_approval"
        && matches!(
            leaf,
            "header"
                | "action_once"
                | "action_session"
                | "action_always"
                | "deadline"
                | "timed_out_notice"
                | "timed_out_card_body"
                | "text_body"
                | "text_choice_once"
                | "text_choice_session"
                | "text_choice_always"
                | "truncated_full_above"
                | "truncated_deny_only"
        ))
        || key == "platform.slack.approval.fallback_text")
    {
        return key.into();
    }
    let own = matches!(
        leaf,
        "header" | "deadline" | "timed_out_notice" | "text_choice_once" | "fallback_text"
    );
    let prefix = match kind {
        ApprovalKind::ScheduleEdit if own => "schedule_edit",
        ApprovalKind::ScheduleBatch if own => "schedule_batch",
        _ => "schedule",
    };
    format!("{stem}.{prefix}_{leaf}")
}
pub fn approval_expired_key(key: &str, kind: ApprovalKind) -> &str {
    if is_schedule_kind(kind) {
        "gateway.approval_expired"
    } else {
        key
    }
}
pub fn with_why(description: &str, why: &str) -> String {
    if why.is_empty() {
        description.to_owned()
    } else {
        format!("{description}\n{why}")
    }
}
pub fn code_fence(command: &str) -> String {
    let (mut run, mut longest) = (0usize, 2usize);
    for b in command.bytes() {
        if b == b'\x60' {
            run += 1;
            longest = longest.max(run)
        } else {
            run = 0
        }
    }
    "\x60".repeat(longest + 1)
}
pub fn fit_fenced(command: &str, fit: impl Fn(usize) -> String) -> (String, String) {
    let (mut lo, mut hi) = (3, code_fence(command).len());
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if code_fence(&fit(mid)).len() <= mid {
            hi = mid
        } else {
            lo = mid + 1
        }
    }
    let preview = fit(lo);
    let fence = code_fence(&preview);
    (preview, fence)
}
pub struct ExecApprovalPrompt {
    pub chat_id: String,
    pub session_key: String,
    pub text: String,
    pub actions: Vec<(String, Choice, String)>,
    pub command: String,
    pub description: String,
    pub smart_denied: bool,
    pub metadata: Option<Value>,
    pub request_id: Option<String>,
    pub kind: ApprovalKind,
}
impl ExecApprovalPrompt {
    pub fn choices(&self) -> Vec<Choice> {
        self.actions.iter().map(|a| a.1).collect()
    }
    /// Call only after actor authentication and the deadline check. Never
    /// accept a response routed to another card or to a deny-only preview.
    pub fn resolve_choice(
        &self,
        session: &str,
        request: &str,
        answer: Choice,
        proof: &CardProof,
    ) -> Choice {
        if session.is_empty()
            || request.is_empty()
            || session != self.session_key
            || self.request_id.as_deref() != Some(request)
            || !proof.whole
            || proof.session != session
            || proof.request != request
            || proof.chat != self.chat_id
            || proof.command != self.command
            || proof.text != self.text
            || !self.choices().contains(&answer)
        {
            Choice::Deny
        } else {
            answer
        }
    }
}
/// Platform text is translated for this card's kind, never process-global.
pub struct CardStyle<'a> {
    pub header: &'a str,
    pub code_open: &'a str,
    pub code_close: &'a str,
    pub reason_label: &'a str,
    pub deadline: &'a str,
    pub audience_prefix: &'a str,
    pub smart_deny_line: &'a str,
    pub full_above: &'a str,
    pub deny_only: &'a str,
    pub card_cap: usize,
    pub command_budget: usize,
    pub reason_budget: usize,
    pub measure: &'a dyn Fn(&str) -> usize,
    pub escape: &'a dyn Fn(&str) -> String,
}
pub struct RenderedCard {
    text: String,
    truncated: bool,
    reason: String,
    command: String,
    kind: ApprovalKind,
}
impl RenderedCard {
    pub fn text(&self) -> &str {
        &self.text
    }
    pub fn truncated(&self) -> bool {
        self.truncated
    }
    pub fn reason(&self) -> &str {
        &self.reason
    }
}
impl CardStyle<'_> {
    fn fit(&self, text: &str, budget: usize) -> String {
        let measured = |s: &str| (self.measure)(&(self.escape)(s));
        let end = fitting_prefix(text, budget, &measured);
        text[..end].to_owned()
    }
    pub fn exec_approval_cmd_budget(&self, reason: &str, smart_denied: bool) -> usize {
        if self.card_cap == 0 {
            return self.command_budget;
        }
        let fixed = format!(
            "{}{}{}{}{}...{}{}",
            self.header,
            self.code_open,
            self.code_close,
            self.reason_label,
            (self.escape)(reason),
            self.deadline,
            if smart_denied {
                self.smart_deny_line
            } else {
                ""
            }
        );
        self.card_cap.saturating_sub((self.measure)(&fixed))
    }
    pub fn render_exec_approval(
        &self,
        kind: ApprovalKind,
        command: &str,
        description: &str,
        smart_denied: bool,
        full_shown: bool,
        audience: &str,
    ) -> RenderedCard {
        let schedule = is_schedule_kind(kind);
        let notice = if full_shown {
            self.full_above
        } else {
            self.deny_only
        };
        let cut = format!(
            "\n\n{}",
            (self.escape)(&notice.replace("{total}", &command.chars().count().to_string()))
        );
        let who = if audience.is_empty() {
            String::new()
        } else {
            format!("{}{}", self.audience_prefix, (self.escape)(audience))
        };
        let who_len = (self.measure)(&who);
        let mut reason = if schedule {
            String::new()
        } else if self.reason_budget > 0 {
            self.fit(description, self.reason_budget)
        } else {
            description.to_owned()
        };
        if self.card_cap > 0 && !schedule {
            let room = self
                .exec_approval_cmd_budget("", smart_denied)
                .saturating_sub(who_len)
                .saturating_sub((self.measure)(&cut))
                .saturating_sub(123);
            reason = self.fit(&reason, room)
        }
        let base = self
            .exec_approval_cmd_budget(&reason, smart_denied)
            .saturating_sub(who_len);
        let (preview, fence) = fit_fenced(command, |n| {
            let budget = base.saturating_sub(2 * (n - 3));
            let shown = self.fit(command, budget);
            if shown == command {
                return shown;
            }
            let left = budget.saturating_sub((self.measure)(&cut));
            self.fit(
                command,
                if schedule {
                    left.saturating_sub(3)
                } else if self.card_cap == 0 {
                    left.max(budget / 2)
                } else {
                    left
                },
            )
        });
        let truncated = preview != command;
        let mut open = self.code_open.replacen("\x60\x60\x60", &fence, 1);
        let mut close = self.code_close.replacen("\x60\x60\x60", &fence, 1);
        if schedule {
            if let Some(i) = open.find(&fence) {
                let start = i + fence.len();
                let len = open[start..]
                    .find(|c: char| c.is_whitespace() || c == '\x60')
                    .unwrap_or(open.len() - start);
                open.replace_range(start..start + len, "");
            }
            close.truncate(close.trim_end_matches('\n').len());
        }
        let mut text = format!(
            "{}{}{}{}",
            self.header,
            open,
            (self.escape)(&preview),
            close
        );
        if !schedule {
            text.push_str(self.reason_label);
            text.push_str(&(self.escape)(&reason))
        }
        if truncated {
            text.push_str(&cut)
        }
        text.push_str(self.deadline);
        text.push_str(&who);
        if smart_denied {
            text.push_str(self.smart_deny_line)
        }
        let overflow = self.card_cap > 0 && (self.measure)(&text) > self.card_cap;
        RenderedCard {
            text,
            truncated: truncated || overflow,
            reason,
            command: command.into(),
            kind,
        }
    }
    pub fn card_reason_with_why(
        &self,
        command: &str,
        description: &str,
        why: &str,
        smart_denied: bool,
        audience: &str,
    ) -> String {
        let full = with_why(description, why);
        let preview = self.render_exec_approval(
            ApprovalKind::Command,
            command,
            &full,
            smart_denied,
            true,
            audience,
        );
        if preview.truncated || preview.reason != full {
            description.to_owned()
        } else {
            full
        }
    }
}
pub struct DeliveryLimits<'a> {
    pub max_length: usize,
    pub max_split_messages: usize,
    pub reports_partial: bool,
    pub format: &'a dyn Fn(&str) -> String,
    pub measure: &'a dyn Fn(&str) -> usize,
}
impl DeliveryLimits<'_> {
    pub fn send_cannot_prove_whole(&self, content: &str) -> bool {
        if self.max_length == 0 {
            return true;
        }
        let rendered = (self.format)(content);
        if (self.measure)(&rendered) <= self.max_length {
            return false;
        }
        if !self.reports_partial {
            return true;
        }
        let chunks = chunk_markdown_message(&rendered, self.max_length, Some(self.measure));
        (self.max_split_messages > 0 && chunks.len() > self.max_split_messages)
            || chunks.iter().any(|s| (self.measure)(s) > self.max_length)
    }
}
pub struct CardProof {
    whole: bool,
    session: String,
    request: String,
    chat: String,
    command: String,
    text: String,
}
impl CardProof {
    pub fn is_whole(&self) -> bool {
        self.whole
    }
}
fn safe_body(kind: ApprovalKind, s: &str) -> Option<String> {
    if !s.contains("\x60\x60\x60") {
        return Some(s.into());
    }
    if kind == ApprovalKind::Command {
        return None;
    }
    let mut out = String::new();
    let mut iter = s.chars().peekable();
    while let Some(c) = iter.next() {
        out.push(c);
        if c != '\x60' {
            continue;
        }
        let mut n = 1;
        while iter.peek() == Some(&'\x60') {
            n += 1;
            iter.next();
        }
        for _ in 1..n {
            if n >= 3 {
                out.push('\u{200c}')
            }
            out.push(c)
        }
    }
    Some(out)
}
/// The host binds the send closure to the same chat and must deliver the
/// full preview as an interim message before enabling affirmative choices.
pub fn card_shows_whole_command(
    prompt: &ExecApprovalPrompt,
    card: &RenderedCard,
    limits: &DeliveryLimits<'_>,
    send: impl FnOnce(&str, &Value) -> Value,
) -> CardProof {
    let mut proof = CardProof {
        whole: false,
        session: prompt.session_key.clone(),
        request: prompt.request_id.clone().unwrap_or_default(),
        chat: prompt.chat_id.clone(),
        command: prompt.command.clone(),
        text: prompt.text.clone(),
    };
    if proof.request.is_empty()
        || proof.chat.is_empty()
        || prompt.command.trim().is_empty()
        || card.command != prompt.command
        || card.kind != prompt.kind
        || card.text != prompt.text
        || limits.send_cannot_prove_whole(&card.text)
    {
        return proof;
    }
    if !card.truncated {
        proof.whole = true;
        return proof;
    }
    let Some(body) = safe_body(prompt.kind, &prompt.command) else {
        return proof;
    };
    let content = format!("\x60\x60\x60\n{body}\n\x60\x60\x60");
    if (limits.format)(&content).matches("\x60\x60\x60").count() > 2
        || limits.send_cannot_prove_whole(&content)
    {
        return proof;
    }
    let mut metadata = prompt
        .metadata
        .clone()
        .filter(Value::is_object)
        .unwrap_or_else(|| serde_json::json!({}));
    metadata["_interim_send"] = Value::Bool(true);
    let result = send(&content, &metadata);
    let raw = &result["raw_response"];
    let clear = |v: &Value| {
        v.is_null()
            || v.as_bool() == Some(false)
            || v.as_array().is_some_and(Vec::is_empty)
            || v.as_str() == Some("")
    };
    proof.whole =
        result["success"] == true && clear(&raw["warnings"]) && clear(&raw["partial_overflow"]);
    proof
}

pub const ORDERED_SCHEDULE_KEYS: &[&str] = &[
    "gateway.exec_approval.header",
    "gateway.exec_approval.action_once",
    "gateway.exec_approval.action_session",
    "gateway.exec_approval.action_always",
    "gateway.exec_approval.deadline",
    "gateway.exec_approval.timed_out_notice",
    "gateway.exec_approval.timed_out_card_body",
    "gateway.exec_approval.text_body",
    "gateway.exec_approval.text_choice_once",
    "gateway.exec_approval.text_choice_session",
    "gateway.exec_approval.text_choice_always",
    "gateway.exec_approval.truncated_full_above",
    "gateway.exec_approval.truncated_deny_only",
    "platform.discord.approval.question",
    "platform.discord.approval.requested_command_label",
    "platform.slack.approval.fallback_text",
    "platform.matrix.approval.typed_hint_once",
    "platform.matrix.approval.typed_hint_session",
    "platform.matrix.approval.typed_hint_always",
    "platform.feishu.approval.action_session",
    "platform.feishu.approval.action_always",
    "platform.telegram.approval.action_once",
    "platform.telegram.approval.action_session",
    "platform.telegram.approval.action_always",
];

pub fn matches_schedule_batch_own(value: &str) -> bool {
    matches!(
        value,
        "gateway.exec_approval.header"
            | "gateway.exec_approval.deadline"
            | "gateway.exec_approval.timed_out_notice"
            | "gateway.exec_approval.text_choice_once"
            | "platform.discord.approval.question"
            | "platform.slack.approval.fallback_text"
            | "platform.matrix.approval.typed_hint_once"
    )
}

pub fn matches_schedule_edit_own(value: &str) -> bool {
    matches!(
        value,
        "gateway.exec_approval.header"
            | "gateway.exec_approval.deadline"
            | "gateway.exec_approval.timed_out_notice"
            | "gateway.exec_approval.text_choice_once"
            | "platform.discord.approval.question"
            | "platform.slack.approval.fallback_text"
            | "platform.matrix.approval.typed_hint_once"
    )
}

pub const EA_MIN_PREVIEW: usize = 120;

crate::native::inputs::fields! {
    @module runtime_inputs;
    ApprovalData {
        jobs,
        kind,
    }
    Raw {
        partial_overflow,
        warnings,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Raw {
        warnings_or_partial_overflow ["warnings", "partial_overflow"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    ApprovalData {
        pattern_key,
    }
}
