//! Approval display subjects and numbered schedule selection.
use super::approval_transport::{ApprovalDecision, ApprovalRequest};
use serde_json::Value;
use std::collections::BTreeSet;

pub const JOBS_PAGE: usize = 9;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ApprovalCard {
    #[default]
    Command,
    Schedule,
    ScheduleEdit,
}

pub fn approval_card(kind: Option<&str>) -> ApprovalCard {
    match kind {
        Some("schedule") => ApprovalCard::Schedule,
        Some("schedule_edit") => ApprovalCard::ScheduleEdit,
        _ => ApprovalCard::Command,
    }
}

impl ApprovalCard {
    pub fn subject<'a>(self, command: &'a str, description: &'a str) -> (&'a str, &'a str) {
        if self == Self::Command {
            (command, description)
        } else {
            (description, "")
        }
    }

    pub fn title(self, batch: bool) -> &'static str {
        match self {
            Self::Command => "⚠ Approve command?",
            Self::Schedule if batch => "⏰ Create scheduled jobs?",
            Self::Schedule => "⏰ Create scheduled job?",
            Self::ScheduleEdit => "⏰ Change scheduled job?",
        }
    }

    pub fn choices(self, offered: &[&str]) -> Vec<String> {
        offered
            .iter()
            .copied()
            .filter(|c| self == Self::Command || *c != "view")
            .map(str::to_owned)
            .collect()
    }

    pub fn choice_label(self, choice: &str) -> &str {
        match (self, choice) {
            (_, "view") => "Show full command",
            (_, "deny") => "Deny",
            (Self::Command, "once") => "Allow once",
            (Self::Command, "session") => "Allow for this session",
            (Self::Command, "always") => "Always allow",
            (_, "once") => "Allow this request",
            (_, "session") => "Allow new jobs this session",
            (_, "always") => "Always allow new jobs",
            _ => choice,
        }
    }

    fn denied(self, batch: bool) -> &'static str {
        match self {
            Self::Command => "Denied",
            Self::Schedule if batch => "Jobs not created",
            Self::Schedule => "Job not created",
            Self::ScheduleEdit => "Job not changed",
        }
    }

    pub fn outcome_label(self, answer: &JobsChoice, batch: usize) -> String {
        let label = match answer.choice.as_str() {
            "deny" => self.denied(batch > 0),
            "once" => "Allowed once",
            "always" => "Always allowed",
            "session" => "Allowed for this session",
            "cancelled" => "Cancelled",
            other => other,
        };
        match &answer.include {
            Some(ids) if batch > 0 => format!("{label} · Selected: {}/{batch}", ids.len()),
            _ => label.to_owned(),
        }
    }

    pub fn timeout_label(self, batch: bool) -> String {
        format!("Timed out. {}", self.denied(batch))
    }
}

pub fn typing_past_suggestion(
    card: ApprovalCard,
    optional: bool,
    choices: &[String],
    typed: &str,
) -> bool {
    !typed.trim().is_empty()
        && card == ApprovalCard::Schedule
        && (optional || choices.iter().any(|c| c == "session"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchJob {
    pub index: usize,
    pub summary: String,
    pub name: String,
}

impl BatchJob {
    pub fn parse(rows: &[Value], redact: impl Fn(&str) -> Option<String>) -> Option<Vec<Self>> {
        let mut seen = BTreeSet::new();
        rows.iter()
            .map(|row| {
                let index = usize::try_from(row["index"].as_u64()?).ok()?;
                if index == 0 || !seen.insert(index) {
                    return None;
                }
                let name = row["name"].as_str().unwrap_or_default();
                let summary = row["summary"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(name);
                Some(Self {
                    index,
                    summary: redact(summary)?,
                    name: redact(name)?,
                })
            })
            .collect()
    }

    pub fn label(&self) -> &str {
        let text = if self.name.is_empty() {
            &self.summary
        } else {
            &self.name
        };
        text.split('\n').next().unwrap_or_default()
    }
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub struct JobsChoice {
    pub choice: String,
    pub include: Option<Vec<usize>>,
}

impl JobsChoice {
    /// Keep the displayed subset with the authenticated answer; never discard the selection.
    pub fn respond(
        self,
        request: &ApprovalRequest,
    ) -> Option<(ApprovalDecision, Option<Vec<usize>>)> {
        if self.choice == "view" || !request.allowed_choices.contains(&self.choice.as_str()) {
            return None;
        }
        Some((request.respond(&self.choice), self.include))
    }
}

pub fn batch_answer(choice: &str, kept: &BTreeSet<usize>) -> JobsChoice {
    let approving = matches!(choice, "once" | "session" | "always");
    if approving && (kept.is_empty() || kept.contains(&0)) {
        return JobsChoice {
            choice: "deny".into(),
            include: None,
        };
    }
    JobsChoice {
        choice: choice.into(),
        include: approving.then(|| kept.iter().copied().collect()),
    }
}

pub fn jobs_page(jobs: &[BatchJob], page: usize, size: usize) -> &[BatchJob] {
    let size = size.clamp(1, JOBS_PAGE);
    let start = (page % jobs.len().div_ceil(size).max(1)) * size;
    &jobs[start..(start + size).min(jobs.len())]
}

pub fn batch_checklist(
    jobs: &[BatchJob],
    kept: &BTreeSet<usize>,
    page: usize,
    size: usize,
    width: usize,
    clip: impl Fn(&str, usize) -> String,
) -> (Vec<String>, String) {
    let shown = jobs_page(jobs, page, size);
    let paged = shown.len() < jobs.len();
    let rows = shown
        .iter()
        .enumerate()
        .map(|(i, job)| {
            let mark = if kept.contains(&job.index) { "x" } else { " " };
            let digit = if paged {
                format!("{}: ", i + 1)
            } else {
                String::new()
            };
            clip(
                &format!("[{mark}] {digit}{}. {}", job.index, job.label()),
                width,
            )
        })
        .collect();
    let mut hint = if kept.is_empty() {
        "No jobs selected".into()
    } else {
        format!("1–{} toggle jobs", shown.len())
    };
    if paged {
        let next = jobs_page(jobs, page.wrapping_add(1), size);
        hint = format!(
            "[{}–{} / {}]  0 ⇒ {}–{}  {hint}",
            shown[0].index,
            shown[shown.len() - 1].index,
            jobs.len(),
            next[0].index,
            next[next.len() - 1].index
        );
    }
    (rows, hint)
}

pub fn batch_full_text(description: &str, jobs: &[BatchJob]) -> (String, String) {
    let (header, body) = description.split_once('\n').unwrap_or((description, ""));
    let mut rest = format!("\n{body}\n");
    let mut listed = Vec::new();
    for job in jobs {
        let text = format!("{}. {}", job.index, job.summary);
        rest = rest.replacen(&format!("\n{text}\n"), "\n", 1);
        listed.push(text);
    }
    let rest = rest.trim_matches('\n');
    if !rest.is_empty() {
        listed.push(rest.to_owned());
    }
    (header.into(), listed.join("\n"))
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    BatchJob {
        index,
        summary,
        name => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn empty_selection_denies_and_edits_are_required() {
        assert_eq!(batch_answer("once", &BTreeSet::new()).choice, "deny");
        assert!(!typing_past_suggestion(
            ApprovalCard::ScheduleEdit,
            true,
            &[],
            "next"
        ));
        assert_eq!(approval_card(None).subject("run", "note"), ("run", "note"));
    }

    #[test]
    fn redaction_failure_refuses_and_details_are_not_repeated() {
        let rows = [json!({"index":1,"summary":"a\nb"})];
        assert!(BatchJob::parse(&rows, |_| None).is_none());
        let jobs = BatchJob::parse(&rows, |s| Some(s.into())).unwrap();
        assert_eq!(
            batch_full_text("header\n1. a\nb\nrest", &jobs).1,
            "1. a\nb\nrest"
        );
    }
}
