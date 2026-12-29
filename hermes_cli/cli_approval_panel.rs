//! Layout and input state share the same visible batch page.
use super::cli_approval_kinds::{
    batch_answer, batch_checklist, batch_full_text, jobs_page, typing_past_suggestion,
    ApprovalCard, BatchJob, JobsChoice, JOBS_PAGE,
};
use super::cli_backtrack_browse::Cells;
use std::collections::BTreeSet;

#[derive(Default)]
pub struct State {
    pub card: ApprovalCard,
    pub command: String,
    pub description: String,
    pub choices: Vec<String>,
    pub selected: usize,
    pub optional: bool,
    pub show_full: bool,
    pub body_printed: bool,
    pub jobs: Vec<BatchJob>,
    pub kept: BTreeSet<usize>,
    pub page: usize,
    pub page_size: usize,
}

pub struct ApprovalPanelLayout {
    pub title: String,
    pub box_width: usize,
    pub body_rows: Vec<String>,
    pub choice_rows: Vec<(usize, String)>,
    pub description_rows: Vec<String>,
    pub compact: bool,
    pub body_cut: bool,
}

pub fn approval_panel_layout(
    state: &mut State,
    available: usize,
    terminal_width: usize,
    cells: &impl Cells,
) -> ApprovalPanelLayout {
    let batch = !state.jobs.is_empty();
    let title = state.card.title(batch).to_owned();
    let (subject, desc) = state.card.subject(&state.command, &state.description);
    let labels: Vec<_> = state
        .choices
        .iter()
        .enumerate()
        .map(|(i, choice)| {
            let marker = if i == state.selected { "❯" } else { " " };
            let prefix = if batch {
                String::new()
            } else {
                format!("{}. ", (i + 1) % 10)
            };
            format!("{marker} {prefix}{}", state.card.choice_label(choice))
        })
        .collect();
    let widest = subject
        .lines()
        .chain(desc.lines())
        .chain(labels.iter().map(String::as_str))
        .chain([title.as_str()])
        .map(|s| cells.width(s))
        .max()
        .unwrap_or(8);
    let box_width = (widest.clamp(8, 60) + 2).min(terminal_width);
    let width = box_width.saturating_sub(2).max(8);
    let wrap = |s: &str| {
        if s.is_empty() {
            Vec::new()
        } else {
            cells.wrap(s, width, true)
        }
    };
    let choice_rows: Vec<_> = labels
        .iter()
        .enumerate()
        .flat_map(|(i, label)| wrap(label).into_iter().map(move |line| (i, line)))
        .collect();
    let notice = match (state.card, state.body_printed) {
        (ApprovalCard::Command, _) => "Command truncated",
        (_, true) => "Full job printed above",
        _ => "Enlarge terminal to see full job",
    };
    let compact;
    let body_cut;
    let mut body;
    let mut description_rows = Vec::new();
    if batch {
        let (header, full) = batch_full_text(&state.description, &state.jobs);
        body = wrap(&header);
        let max = JOBS_PAGE.min(state.jobs.len());
        let fit = |chrome| {
            let mut size = max;
            for _ in 0..3 {
                let (_, hint) =
                    batch_checklist(&state.jobs, &state.kept, state.page, size, width, |s, w| {
                        cells.clip(s, w)
                    });
                let used = chrome + body.len() + wrap(&hint).len() + choice_rows.len();
                size = available.saturating_sub(used).clamp(1, max);
            }
            size
        };
        let full_size = fit(5usize);
        compact = full_size < max;
        let size = if compact { fit(3) } else { full_size };
        if state.page_size != 0 && state.page_size != size {
            let first = jobs_page(&state.jobs, state.page, state.page_size)[0].index;
            state.page = state
                .jobs
                .iter()
                .position(|j| j.index == first)
                .unwrap_or(0)
                / size;
        }
        state.page_size = size;
        let (rows, hint) =
            batch_checklist(&state.jobs, &state.kept, state.page, size, width, |s, w| {
                cells.clip(s, w)
            });
        body.extend(rows);
        body.extend(wrap(&hint));
        let used = body.len() + choice_rows.len() + if compact { 3 } else { 5 };
        let details = wrap(&full);
        body_cut = used + details.len() > available;
        if body_cut {
            body.extend(
                wrap(notice)
                    .into_iter()
                    .take(available.saturating_sub(used)),
            );
        } else {
            body.extend(details);
        }
    } else {
        body = wrap(subject);
        if !state.show_full && state.choices.iter().any(|s| s == "view") && body.len() > 4 {
            body.truncate(3);
            body.extend(wrap("Choose Show full command to expand."));
        }
        compact = 5 + body.len() + choice_rows.len() > available;
        let used = choice_rows.len() + if compact { 3 } else { 5 };
        let room = available.saturating_sub(used).max(1);
        body_cut = body.len() > room;
        if body_cut {
            body.truncate(room.saturating_sub(1).max(1));
            body.extend(wrap(notice));
        }
        let remaining = available
            .saturating_sub(used + body.len() + usize::from(!compact))
            .min(10);
        if remaining > 0 {
            description_rows = wrap(desc);
            if description_rows.len() > remaining {
                description_rows.truncate((remaining - 1).max(1));
                description_rows.push("Description truncated".into());
            }
        }
    }
    ApprovalPanelLayout {
        title,
        box_width,
        body_rows: body,
        choice_rows,
        description_rows,
        compact,
        body_cut,
    }
}

#[derive(Debug, PartialEq)]
pub enum Action {
    Redraw,
    Insert(char),
    DismissAfterInput,
    Answer(JobsChoice),
}

impl State {
    pub fn approval_digit(&mut self, index: usize, typed: &str) -> Action {
        if index > 9 {
            return Action::Redraw;
        }
        if typing_past_suggestion(self.card, self.optional, &self.choices, typed) {
            return Action::Insert((b'0' + ((index + 1) % 10) as u8) as char);
        }
        if !self.jobs.is_empty() {
            let size = if self.page_size == 0 {
                JOBS_PAGE
            } else {
                self.page_size
            };
            let shown = jobs_page(&self.jobs, self.page, size);
            if index == 9 && shown.len() < self.jobs.len() {
                self.page = self.page.wrapping_add(1);
            } else if let Some(job) = shown.get(index) {
                if !self.kept.remove(&job.index) {
                    self.kept.insert(job.index);
                }
            }
            return Action::Redraw;
        }
        if index >= self.choices.len() {
            return Action::Redraw;
        }
        self.selected = index;
        self.approval_enter(typed)
    }

    pub fn approval_enter(&mut self, typed: &str) -> Action {
        if typing_past_suggestion(self.card, self.optional, &self.choices, typed) {
            return Action::DismissAfterInput;
        }
        let Some(choice) = self.choices.get(self.selected) else {
            return Action::Redraw;
        };
        if choice == "view" {
            self.show_full = true;
            return Action::Redraw;
        }
        if self.jobs.is_empty() {
            Action::Answer(JobsChoice {
                choice: choice.clone(),
                include: None,
            })
        } else {
            self.kept
                .retain(|index| self.jobs.iter().any(|j| j.index == *index));
            Action::Answer(batch_answer(choice, &self.kept))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_text_bypasses_only_optional_schedules() {
        let mut s = State {
            card: ApprovalCard::Schedule,
            optional: true,
            choices: vec!["deny".into()],
            ..Default::default()
        };
        assert_eq!(s.approval_digit(9, "hello"), Action::Insert('0'));
        assert_eq!(s.approval_enter("hello"), Action::DismissAfterInput);
        s.card = ApprovalCard::ScheduleEdit;
        assert!(matches!(s.approval_enter("hello"), Action::Answer(_)));
    }

    #[test]
    fn digits_address_only_the_visible_page() {
        let mut s = State {
            page_size: 2,
            choices: vec!["once".into()],
            ..Default::default()
        };
        s.jobs = (1..=4)
            .map(|index| BatchJob {
                index,
                name: String::new(),
                summary: String::new(),
            })
            .collect();
        s.approval_digit(9, "");
        s.approval_digit(0, "");
        assert_eq!(s.kept, BTreeSet::from([3]));
        s.approval_digit(0, "");
        assert_eq!(
            s.approval_enter(""),
            Action::Answer(batch_answer("deny", &s.kept))
        );
    }
}
