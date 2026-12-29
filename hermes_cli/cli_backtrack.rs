//! Edit, resend and fork against a stable user-turn projection.
use super::cli_backtrack_browse::{transcript_turns, Cells, Pager, Panel, Turn, View};
use crate::persistence::sqlite::conversation::_store::rewind::{
    plan_user_turn_rewind, rewind_user_turn, RewindOutcome,
};
use rusqlite::Connection;
use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub session_id: String,
    pub ordinal: usize,
    pub expected: String,
}

impl Target {
    pub fn number(&self) -> usize {
        self.ordinal.saturating_add(1)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct BacktrackResend {
    pub target: Target,
    pub text: String,
}

#[derive(Debug, PartialEq)]
pub enum Action {
    None,
    Primed,
    Replay,
    Browse,
    Cancelled,
    Prefill(String),
    Submit(BacktrackResend),
    Fork(Target),
}

#[derive(Default)]
pub struct Backtrack {
    pub primed: bool,
    pub edit: Option<Target>,
    pub picker: Option<Picker>,
}

pub struct Picker {
    pub pager: Pager,
    pub turns: Vec<Turn>,
    pub selected: usize,
    session: String,
}

impl Picker {
    pub fn render(&mut self, mut view: View<'_>, cells: &impl Cells) -> Panel {
        view.selected_ordinal = self.selected;
        self.pager.render_pager(&self.turns, &view, cells)
    }

    fn step(&mut self, delta: isize) {
        self.selected = self
            .selected
            .saturating_add_signed(delta)
            .min(self.turns.len().saturating_sub(1));
        self.pager.reveal = true;
    }

    fn scroll(&mut self, delta: isize, page: bool) {
        let rows = if page {
            let visible = if self.pager.page == 0 {
                10
            } else {
                self.pager.page
            };
            delta.saturating_mul(visible.saturating_sub(1).max(1) as isize)
        } else {
            delta
        };
        self.pager.scroll_offset = self.pager.scroll_offset.saturating_add_signed(rows);
    }
}

/// Starts and prompt extraction must use the same visible user ordinals as the rewind planner.
pub fn projected_turns(
    history: &[Value],
    starts: &[usize],
    typed: impl Fn(&Value) -> Option<String>,
    visible: impl Fn(&Value) -> Option<String>,
) -> Option<Vec<Turn>> {
    let prompts = starts
        .iter()
        .map(|i| typed(history.get(*i)?))
        .collect::<Option<Vec<_>>>()?;
    let turns = transcript_turns(history, starts, &prompts, visible);
    (turns.len() == starts.len()).then_some(turns)
}

impl Backtrack {
    pub fn escape(
        &mut self,
        session: &str,
        turns: &[Turn],
        blocked: bool,
        draft: bool,
        double: bool,
    ) -> Action {
        if self.picker.take().is_some() {
            self.primed = false;
            return Action::Cancelled;
        }
        if draft || blocked {
            self.primed = false;
            if double && draft {
                self.edit = None;
                return Action::Replay;
            }
            return Action::None;
        }
        if !double && !self.primed {
            self.primed = true;
            return if self.edit.is_none() && !turns.is_empty() {
                Action::Primed
            } else {
                Action::None
            };
        }
        self.primed = false;
        if self.edit.take().is_some() {
            return Action::Cancelled;
        }
        self.rewind_command("/rewind", session, turns, false)
            .unwrap_or(Action::None)
    }

    pub fn rewind_command(
        &mut self,
        cmd: &str,
        session: &str,
        turns: &[Turn],
        blocked: bool,
    ) -> Result<Action, &'static str> {
        self.primed = false;
        if blocked || self.picker.is_some() {
            return Err("busy");
        }
        let words = cmd.split_whitespace().collect::<Vec<_>>();
        let (number, fork) = match words.as_slice() {
            ["/rewind"] => {
                let selected = turns.len().checked_sub(1).ok_or("no_previous")?;
                let mut pager = Pager::default();
                pager.reveal = true;
                self.picker = Some(Picker {
                    pager,
                    turns: turns.to_vec(),
                    selected,
                    session: session.into(),
                });
                return Ok(Action::Browse);
            }
            ["/rewind", n] => (*n, false),
            ["/rewind", mode, n] if mode.eq_ignore_ascii_case("fork") => (*n, true),
            _ => return Err("usage"),
        };
        if !number.bytes().all(|c| c.is_ascii_digit()) {
            return Err("usage");
        }
        let ordinal = number
            .parse::<usize>()
            .ok()
            .and_then(|n| n.checked_sub(1))
            .ok_or("invalid")?;
        let expected = turns.get(ordinal).ok_or("invalid")?.0.clone();
        Ok(self.pick(
            Target {
                ordinal,
                expected,
                session_id: session.into(),
            },
            fork,
        ))
    }

    fn pick(&mut self, target: Target, fork: bool) -> Action {
        self.edit = None;
        if fork {
            return Action::Fork(target);
        }
        let text = target.expected.clone();
        self.edit = Some(target);
        Action::Prefill(text)
    }

    pub fn key(&mut self, key: &str) -> Action {
        self.primed = false;
        let Some(picker) = self.picker.as_mut() else {
            if key == "ctrl-c" && self.edit.take().is_some() {
                return Action::Cancelled;
            }
            return Action::Replay;
        };
        match key {
            "left" | "h" => picker.step(-1),
            "right" | "l" => picker.step(1),
            "up" | "k" => picker.scroll(-1, false),
            "down" | "j" => picker.scroll(1, false),
            "pageup" => picker.scroll(-1, true),
            "pagedown" => picker.scroll(1, true),
            "enter" | "f" => {
                let Some(turn) = picker.turns.get(picker.selected) else {
                    return Action::None;
                };
                let target = Target {
                    ordinal: picker.selected,
                    expected: turn.0.clone(),
                    session_id: picker.session.clone(),
                };
                self.picker = None;
                return self.pick(target, key == "f");
            }
            _ => {
                self.picker = None;
                return if matches!(key, "q" | "escape" | "ctrl-c") {
                    Action::Cancelled
                } else {
                    Action::Replay
                };
            }
        }
        Action::Browse
    }

    pub fn submit(&mut self, raw: &str, busy: bool, images: bool) -> Action {
        self.primed = false;
        let Some(target) = self.edit.take() else {
            return Action::Replay;
        };
        let text = raw.trim();
        if text.is_empty() && !images {
            return Action::Cancelled;
        }
        if busy || images || text.starts_with(['/', '!']) {
            return Action::Replay;
        }
        Action::Submit(BacktrackResend {
            target,
            text: text.into(),
        })
    }
}

/// Keep the submitted draft available to the caller if validation or commit fails.
pub fn apply_resend(
    db: &mut Connection,
    item: &BacktrackResend,
    current: &str,
    busy: bool,
    typed: impl Fn(&Value) -> Option<String>,
) -> Result<(String, RewindOutcome), &'static str> {
    if busy || item.target.session_id != current || item.text.trim().is_empty() {
        return Err("target_changed");
    }
    let outcome = commit(db, current, &item.target, typed)?;
    Ok((item.text.clone(), outcome))
}

fn commit(
    db: &mut Connection,
    session: &str,
    target: &Target,
    typed: impl Fn(&Value) -> Option<String>,
) -> Result<RewindOutcome, &'static str> {
    let ordinal = isize::try_from(target.ordinal).map_err(|_| "invalid")?;
    let plan = plan_user_turn_rewind(db, session, ordinal, false).map_err(|_| "target_changed")?;
    if typed(plan.content()).as_deref() != Some(target.expected.as_str()) {
        return Err("target_changed");
    }
    rewind_user_turn(db, plan).map_err(|_| "rewind_failed")
}

pub fn fork(
    db: &mut Connection,
    target: &Target,
    current: &str,
    branch: impl FnOnce(&mut Connection, &str) -> Option<String>,
    typed: impl Fn(&Value) -> Option<String>,
) -> Result<(String, String), &'static str> {
    if current != target.session_id {
        return Err("target_changed");
    }
    let child = branch(db, current)
        .filter(|id| !id.is_empty() && id != current)
        .ok_or("branch_refused")?;
    commit(db, &child, target, typed)?;
    Ok((child, target.expected.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browsing_and_cancel_leave_history_intact() {
        let mut state = Backtrack::default();
        let turns = [("a".into(), "".into()), ("b".into(), "".into())];
        assert_eq!(
            state.escape("s", &turns, false, false, false),
            Action::Primed
        );
        assert_eq!(
            state.escape("s", &turns, false, false, false),
            Action::Browse
        );
        state.key("left");
        assert_eq!(state.key("enter"), Action::Prefill("a".into()));
        assert_eq!(state.submit(" /model", false, false), Action::Replay);
        assert!(state.edit.is_none());
    }

    #[test]
    fn foreign_session_never_rewinds() {
        let item = BacktrackResend {
            target: Target {
                session_id: "s".into(),
                ordinal: 0,
                expected: "a".into(),
            },
            text: "b".into(),
        };
        let mut db = Connection::open_in_memory().unwrap();
        assert!(matches!(
            apply_resend(&mut db, &item, "other", false, |_| panic!()),
            Err("target_changed")
        ));
    }
}
