//! Per-profile run tracking. A wake is an inert notice for human review, never an inference trigger.
use super::{
    registry::Registration,
    spawn::{Cancellation, HookResult},
};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
pub const WAKE_EXIT_CODE: i32 = 2;
pub const WAKE_OUTPUT_LIMIT: usize = 100_000;
pub const MAX_LIVE_RUNS: usize = 64;
pub const MAX_TRACKED_FILES: usize = 4096;
pub fn wake_output(result: &HookResult) -> String {
    let text = if result.stderr.trim().is_empty() {
        &result.stdout
    } else {
        &result.stderr
    };
    let start = text
        .char_indices()
        .rev()
        .nth(WAKE_OUTPUT_LIMIT - 1)
        .map_or(0, |v| v.0);
    text[start..].trim().into()
}
type Route = (String, String);
type Key = (String, String, String);
struct Run {
    registration: Registration,
    session_ids: BTreeSet<String>,
    revision: u64,
    token: Cancellation,
    id: u64,
}
pub struct Ticket {
    key: Key,
    id: u64,
    pub cancel: Cancellation,
}
pub struct Notice {
    pub session_key: String,
    pub hook_key: String,
    pub edit_path: String,
    pub revision: u64,
    pub output: String,
    pub number: u64,
    pub limit: u64,
    registration: Registration,
}
#[derive(Default)]
pub struct Runs {
    live: BTreeMap<Key, Run>,
    streaks: BTreeMap<Route, u64>,
    turns: BTreeSet<String>,
    held: VecDeque<Notice>,
    revisions: VecDeque<(Route, String, u64)>,
    closed: bool,
    next: u64,
}
impl Runs {
    fn next_revision(&mut self, session: &str, path: &str, call: &str) -> u64 {
        if path.is_empty() {
            return 0;
        }
        let key = (session.into(), path.into());
        let previous = self
            .revisions
            .iter()
            .position(|v| v.0 == key)
            .and_then(|i| self.revisions.remove(i));
        let rev = match previous {
            Some((_, id, r)) if !call.is_empty() && id == call => r,
            Some((_, _, r)) => r.saturating_add(1),
            None => 1,
        };
        self.revisions.push_back((key, call.into(), rev));
        if self.revisions.len() > MAX_TRACKED_FILES {
            self.revisions.pop_front();
        }
        rev
    }
    pub fn superseded_by(&self, n: &Notice) -> Option<u64> {
        self.revisions
            .iter()
            .find(|((session, path), _, v)| {
                session == &n.session_key && path == &n.edit_path && *v > n.revision
            })
            .map(|v| v.2)
    }
    pub fn live_run_count(&self) -> usize {
        self.live
            .values()
            .filter(|r| !r.registration.cancelled() && !r.token.cancelled())
            .count()
    }
    /// The caller supplies an authenticated session and the normalized path of a confirmed edit.
    pub fn start(
        &mut self,
        reg: &Registration,
        session: &str,
        sid: &str,
        path: &str,
        call: &str,
    ) -> Result<Ticket, &'static str> {
        if self.closed
            || session.trim().is_empty()
            || sid.trim().is_empty()
            || reg.cancelled()
            || !reg.spec().async_rewake
        {
            return Err("unroutable hook");
        }
        self.live
            .retain(|_, r| !r.registration.cancelled() && !r.token.cancelled());
        let path = if reg.spec().event == "post_tool_call" {
            path
        } else {
            ""
        };
        let hook = reg.key();
        let limit = reg.spec().max_consecutive_wakes;
        let key = (hook.clone(), session.into(), path.into());
        if limit > 0
            && self
                .streaks
                .get(&(hook, session.into()))
                .copied()
                .unwrap_or(0)
                >= limit
        {
            return Err("waiting for human response");
        }
        if !self.live.contains_key(&key)
            && self
                .live
                .values()
                .filter(|r| r.registration.profile == reg.profile)
                .count()
                >= MAX_LIVE_RUNS
        {
            return Err("too many hooks");
        }
        self.next = self.next.checked_add(1).ok_or("run generation exhausted")?;
        let revision = self.next_revision(session, path, call);
        let cancel = Cancellation::default();
        let run = Run {
            registration: reg.clone(),
            session_ids: BTreeSet::from([sid.into()]),
            token: cancel.clone(),
            revision,
            id: self.next,
        };
        if let Some(old) = self.live.insert(key.clone(), run) {
            old.token.cancel();
        }
        Ok(Ticket {
            key,
            id: self.next,
            cancel,
        })
    }
    /// Accept only the already filtered output of Invocation::run_once for the corresponding ticket.
    pub fn finish(&mut self, ticket: Ticket, result: Option<&Value>) -> Option<Notice> {
        if self.live.get(&ticket.key)?.id != ticket.id {
            return None;
        }
        let run = self.live.remove(&ticket.key)?;
        if run.registration.cancelled() || run.token.cancelled() {
            return None;
        }
        let output = result?["wake"].as_str()?;
        let (hook_key, session_key, edit_path) = ticket.key;
        let limit = run.registration.spec().max_consecutive_wakes;
        let number = self
            .streaks
            .entry((hook_key.clone(), session_key.clone()))
            .or_default();
        if limit > 0 && *number >= limit {
            return None;
        }
        *number = number.saturating_add(1);
        let n = Notice {
            session_key,
            hook_key,
            edit_path,
            revision: run.revision,
            output: output.chars().take(WAKE_OUTPUT_LIMIT).collect(),
            number: *number,
            limit,
            registration: run.registration,
        };
        if !n.edit_path.is_empty() && self.turns.contains(&n.session_key) {
            self.held.push_back(n);
            if self.held.len() > MAX_LIVE_RUNS {
                self.held.pop_front();
            }
            None
        } else {
            Some(n)
        }
    }
    pub fn turn_start(&mut self, session: &str, human: bool) {
        self.turns.insert(session.into());
        if human {
            self.streaks.retain(|(_, s), _| s != session);
        }
    }
    pub fn turn_end(&mut self, session: &str) -> Vec<Notice> {
        self.turns.remove(session);
        let mut out = vec![];
        for _ in 0..self.held.len() {
            let Some(n) = self.held.pop_front() else {
                break;
            };
            if n.registration.cancelled() {
                continue;
            }
            if n.session_key == session {
                out.push(n);
            } else {
                self.held.push_back(n);
            }
        }
        out
    }
    pub fn cancel_session(&mut self, session: &str) -> usize {
        let old = self.live.len();
        let mut routes = BTreeSet::from([session.to_owned()]);
        self.live.retain(|(_, s, _), r| {
            if s == session || r.session_ids.contains(session) {
                r.token.cancel();
                routes.insert(s.clone());
                false
            } else {
                true
            }
        });
        self.held.retain(|n| !routes.contains(&n.session_key));
        self.turns.retain(|s| !routes.contains(s));
        self.streaks.retain(|(_, s), _| !routes.contains(s));
        self.revisions.retain(|((s, _), _, _)| !routes.contains(s));
        old - self.live.len()
    }
    pub fn cancel_hooks(&mut self, keys: &BTreeSet<String>) {
        self.live.retain(|(key, _, _), r| {
            if keys.contains(key) {
                r.token.cancel();
                false
            } else {
                true
            }
        });
        self.streaks.retain(|(key, _), _| !keys.contains(key));
        self.held.retain(|n| !keys.contains(&n.hook_key));
    }
    pub fn stop_all(&mut self, fence: bool) -> usize {
        let count = self.live.len();
        for run in self.live.values() {
            run.token.cancel();
        }
        self.live.clear();
        self.held.clear();
        self.turns.clear();
        self.streaks.clear();
        self.revisions.clear();
        self.closed |= fence;
        count
    }
}
impl Drop for Runs {
    fn drop(&mut self) {
        self.stop_all(true);
    }
}

pub const STOP_GRACE_SECONDS: f64 = 2.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    WakeEvent {
        edit_path,
    }
}

crate::native::inputs::required! {
    Args {
        path,
    }
    Event {
        session_key,
    }
    Result {
        error,
        returncode,
        timed_out,
    }
    WakeEvent {
        session_key,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Kwargs {
        result ["result"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Kwargs {
        session_id_or_parent_session_id ["session_id", "parent_session_id"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Args {
        path,
    }
    Event {
        edit_path,
        edit_revision || 0,
        session_key || "",
        superseded_by || 0,
    }
    Kwargs {
        args,
        new_session_id,
        old_session_id,
        parent_session_id || "",
        result,
        session_id,
        tool_call_id || "",
        tool_name,
        user_message || "",
    }
}

crate::native::inputs::assign! {
    Event {
        set_hook_key ["_hook_key"],
        set_superseded_by ["superseded_by"],
    }
}

crate::native::inputs::checks! {
    WakeEvent {
        has_edit_path ["edit_path"] truthy,
    }
}
