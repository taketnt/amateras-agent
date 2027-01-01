//! Session-indexed, single-consumer gateway clarifications.
use super::{gate::Choice, human_input_hooks::ClarifyQuestion};
use crate::gateway::approval_actor::{Actor, Authority};
use serde_json::Value;
use std::{
    sync::{
        mpsc::{self, Receiver, RecvTimeoutError, SyncSender},
        Mutex,
    },
    time::{Duration, Instant},
};

pub const TEXT_RESOLVED: &str = "resolved";
pub const TEXT_REJECTED_PROSE: &str = "rejected_prose";
pub const TEXT_REJECTED_SELECTION: &str = "rejected_selection";
pub const TEXT_NO_PENDING: &str = "no_pending";
pub const SKIP_WORD: &str = "skip";
pub const SKIPPED: &str = "\0skipped";
pub const CANCELLED: &str = "\0cancelled";

#[derive(Clone)]
pub struct Entry {
    pub question: ClarifyQuestion,
    pub session_key: String,
    pub awaiting_text: bool,
    pub literal_text: bool,
}
struct Pending {
    token: std::sync::Arc<()>,
    entry: Entry,
    authority: Authority,
    tx: SyncSender<String>,
    deadline: Option<Instant>,
}
#[derive(Default)]
pub struct ClarifyGateway {
    entries: Mutex<Vec<Pending>>,
}
pub struct Waiter<'a> {
    queue: &'a ClarifyGateway,
    id: String,
    rx: Receiver<String>,
    deadline: Option<Instant>,
    token: std::sync::Arc<()>,
}

fn label(s: &str) -> String {
    let lower = s.trim().to_lowercase();
    lower
        .strip_suffix("(recommended)")
        .unwrap_or(&lower)
        .trim()
        .to_owned()
}
fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}
fn selection(entry: &Entry, raw: &str) -> Result<String, &'static str> {
    let text = raw.trim();
    if text.contains('\0') {
        return Err(TEXT_REJECTED_PROSE);
    }
    let choices = &entry.question.choices;
    let multi = entry.question.multi_select;
    let comma = multi && text.contains(',');
    let words: Vec<_> = text.split_whitespace().collect();
    let numeric = multi && words.len() > 1 && words.iter().all(|p| digits(p));
    let parts = if comma {
        text.split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
    } else if numeric {
        words
    } else {
        vec![text]
    };
    let longest = choices
        .iter()
        .map(|s| s.split_whitespace().count())
        .max()
        .unwrap_or(1)
        .max(1);
    let shaped = numeric
        || text.parse::<i64>().is_ok()
        || (comma
            && !parts.is_empty()
            && parts
                .iter()
                .all(|s| s.split_whitespace().count() <= longest));
    let mut selected = Vec::new();
    for p in parts {
        let position = if !entry.literal_text && (!multi || digits(p)) {
            p.parse::<usize>()
                .ok()
                .and_then(|i| i.checked_sub(1))
                .and_then(|i| choices.get(i))
        } else {
            None
        };
        let found = position.or_else(|| choices.iter().find(|c| label(c) == label(p)));
        let Some(s) = found else {
            selected.clear();
            break;
        };
        if !multi {
            return Ok(s.trim().into());
        }
        if !selected.contains(&s.trim()) {
            selected.push(s.trim());
        }
    }
    if !selected.is_empty() {
        return serde_json::to_string(&selected).map_err(|_| TEXT_REJECTED_SELECTION);
    }
    if text.eq_ignore_ascii_case(SKIP_WORD) {
        return Ok(SKIPPED.into());
    }
    if entry.awaiting_text {
        return Ok(text.to_owned());
    }
    Err(if shaped {
        TEXT_REJECTED_SELECTION
    } else {
        TEXT_REJECTED_PROSE
    })
}
impl Pending {
    fn live(&self) -> bool {
        self.deadline.is_none_or(|d| Instant::now() < d)
    }
}
impl ClarifyGateway {
    pub fn register(
        &self,
        key: &str,
        mut question: ClarifyQuestion,
        authority: Authority,
        timeout: Duration,
    ) -> Result<Waiter<'_>, &'static str> {
        let mut entries = self.entries.lock().map_err(|_| "queue unavailable")?;
        let id = question.id.clone();
        if id.trim().is_empty()
            || key.trim().is_empty()
            || entries.iter().any(|p| p.entry.question.id == id)
        {
            return Err("invalid or duplicate clarification");
        }
        let awaiting_text = question.choices.is_empty();
        question.multi_select &= !awaiting_text;
        let deadline = if timeout.is_zero() {
            None
        } else {
            Some(
                Instant::now()
                    .checked_add(timeout)
                    .ok_or("timeout too large")?,
            )
        };
        let (tx, rx) = mpsc::sync_channel(1);
        let token = std::sync::Arc::new(());
        entries.push(Pending {
            token: token.clone(),
            entry: Entry {
                question,
                session_key: key.into(),
                awaiting_text,
                literal_text: false,
            },
            authority,
            tx,
            deadline,
        });
        Ok(Waiter {
            queue: self,
            id,
            rx,
            deadline,
            token,
        })
    }
    pub fn get_pending(&self, id: &str) -> Option<Entry> {
        self.entries
            .lock()
            .ok()?
            .iter()
            .find(|p| p.live() && p.entry.question.id == id)
            .map(|p| p.entry.clone())
    }
    pub fn get_pending_for_session(&self, key: &str, include_choices: bool) -> Option<Entry> {
        self.entries
            .lock()
            .ok()?
            .iter()
            .find(|p| {
                p.live() && p.entry.session_key == key && (include_choices || p.entry.awaiting_text)
            })
            .map(|p| p.entry.clone())
    }
    pub fn has_pending(&self, key: &str) -> bool {
        self.get_pending_for_session(key, true).is_some()
    }
    pub fn mark_awaiting_text(&self, id: &str, literal: bool) -> bool {
        let Ok(mut entries) = self.entries.lock() else {
            return false;
        };
        let Some(p) = entries
            .iter_mut()
            .find(|p| p.live() && p.entry.question.id == id)
        else {
            return false;
        };
        p.entry.awaiting_text = true;
        p.entry.literal_text = literal;
        true
    }
    pub fn attempt_text_response(
        &self,
        key: &str,
        id: &str,
        actor: &Actor,
        response: &str,
    ) -> &'static str {
        self.answer(key, id, actor, response, true)
    }
    pub fn resolve_gateway_clarify(
        &self,
        key: &str,
        id: &str,
        actor: &Actor,
        response: &str,
    ) -> bool {
        self.answer(key, id, actor, response, false) == TEXT_RESOLVED
    }
    fn answer(
        &self,
        key: &str,
        id: &str,
        actor: &Actor,
        response: &str,
        typed: bool,
    ) -> &'static str {
        let Ok(mut entries) = self.entries.lock() else {
            return TEXT_NO_PENDING;
        };
        let Some(i) = entries.iter().position(|p| {
            p.entry.session_key == key
                && p.entry.question.id == id
                && p.live()
                && p.authority.may_answer(actor, Choice::Once, true)
        }) else {
            return TEXT_NO_PENDING;
        };
        let value = if typed {
            match selection(&entries[i].entry, response) {
                Ok(v) => v,
                Err(e) => return e,
            }
        } else {
            response.into()
        };
        if entries[i].live() && entries.remove(i).tx.try_send(value).is_ok() {
            TEXT_RESOLVED
        } else {
            TEXT_NO_PENDING
        }
    }
    pub fn clear_session(&self, key: &str) -> usize {
        let mut entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        let len = entries.len();
        entries.retain(|p| {
            if p.entry.session_key != key {
                return true;
            }
            let _ = p.tx.try_send(CANCELLED.into());
            false
        });
        len - entries.len()
    }
}
impl Waiter<'_> {
    pub fn wait_for_response(
        self,
        mut interrupted: impl FnMut() -> bool,
        mut heartbeat: impl FnMut(),
    ) -> Option<String> {
        loop {
            let tick = Duration::from_secs(1);
            let left = self.deadline.map_or(tick, |d| {
                d.saturating_duration_since(Instant::now()).min(tick)
            });
            match self.rx.recv_timeout(left) {
                Ok(v) => return Some(v),
                Err(RecvTimeoutError::Disconnected) => return Some(CANCELLED.into()),
                Err(RecvTimeoutError::Timeout) => {
                    if self.deadline.is_some_and(|d| Instant::now() >= d) {
                        return self.rx.try_recv().ok();
                    }
                    if interrupted() {
                        return Some(self.rx.try_recv().unwrap_or_else(|_| CANCELLED.into()));
                    }
                    heartbeat();
                }
            }
        }
    }
}
impl Drop for Waiter<'_> {
    fn drop(&mut self) {
        if let Ok(mut entries) = self.queue.entries.lock() {
            entries.retain(|p| {
                p.entry.question.id != self.id || !std::sync::Arc::ptr_eq(&p.token, &self.token)
            });
        }
    }
}
pub fn resolve_clarify_timeout(config: &Value) -> i64 {
    let value = if config["clarify"]["timeout"].is_null() {
        &config["agent"]["clarify_timeout"]
    } else {
        &config["clarify"]["timeout"]
    };
    value
        .as_i64()
        .or_else(|| value.as_str()?.trim().parse().ok())
        .unwrap_or(90)
}

crate::hermes_cli::config::readers! {
    Config {
        clarify_timeout ["clarify", "timeout"],
        agent_clarify_timeout ["agent", "clarify_timeout"] => 90,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Config {
        agent || {},
        clarify || {},
    }
}
