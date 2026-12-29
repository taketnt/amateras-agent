//! Call-scoped creation tracking. Session completion only produces a review list.
use super::disk_cleanup::{Candidate, Inspect, Tracker, ALLOWED_CATEGORIES};
use crate::approval::detection::shell_tokens::shell_tokens_with_spans;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

fn paths(tool: &str, args: &Value) -> BTreeSet<PathBuf> {
    match tool {
        "write_file" | "patch" => args["path"]
            .as_str()
            .map(PathBuf::from)
            .into_iter()
            .filter(|p| p.is_absolute())
            .collect(),
        "terminal" => args["command"]
            .as_str()
            .and_then(|cmd| shell_tokens_with_spans(cmd, 0).ok())
            .unwrap_or_default()
            .into_iter()
            .map(|word| PathBuf::from(word.value))
            .filter(|p| p.is_absolute())
            .collect(),
        _ => BTreeSet::new(),
    }
}
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Call {
    pub session_id: String,
    pub task_id: String,
    pub tool_call_id: String,
    pub tool_name: String,
}
#[derive(Default)]
pub struct Hooks {
    pending: BTreeMap<Call, (i64, BTreeSet<PathBuf>)>,
    recent: BTreeMap<String, BTreeSet<PathBuf>>,
}
pub fn register() -> Hooks {
    Hooks::default()
}
impl Hooks {
    pub fn pre_tool_call(
        &mut self,
        state: &Tracker,
        host: &impl Inspect,
        call: Call,
        args: &Value,
        now: i64,
    ) {
        if call.session_id.is_empty() || call.tool_call_id.is_empty() || now < 0 {
            return;
        }
        self.pending
            .retain(|_, (ts, _)| *ts <= now && now - *ts <= 3600);
        if let Some((_, paths)) = self.pending.get_mut(&call) {
            paths.clear();
            return;
        }
        let absent = paths(&call.tool_name, args)
            .into_iter()
            .filter(|path| state.scope.is_safe_path(path) && matches!(host.inspect(path), Ok(None)))
            .collect();
        self.pending.insert(call, (now, absent));
    }
    pub fn post_tool_call(
        &mut self,
        state: &mut Tracker,
        host: &impl Inspect,
        call: &Call,
        args: &Value,
        now: i64,
    ) {
        let Some((ts, absent)) = self.pending.remove(call) else {
            return;
        };
        if now < ts || now - ts > 3600 {
            return;
        }
        for path in paths(&call.tool_name, args).intersection(&absent) {
            if let Some(category) = state.scope.guess_category(path) {
                if state.track(host, path, category, now) && category == "test" {
                    self.recent
                        .entry(call.session_id.clone())
                        .or_default()
                        .insert(path.clone());
                }
            }
        }
    }
    pub fn on_session_end(
        &mut self,
        state: &Tracker,
        host: &impl Inspect,
        session_id: &str,
        now: i64,
    ) -> Vec<Candidate> {
        self.pending.retain(|call, _| call.session_id != session_id);
        let Some(created) = self.recent.remove(session_id) else {
            return Vec::new();
        };
        state
            .quick(host, now)
            .into_iter()
            .filter(|c| c.category == "test" && created.contains(&c.facts.canonical))
            .collect()
    }
}
pub enum Reply {
    Status(Value),
    Pending(Vec<Candidate>),
    Tracked(bool),
    Forgotten(bool),
}
pub fn handle_slash(
    state: &mut Tracker,
    host: &impl Inspect,
    argv: &[&str],
    now: i64,
) -> Result<Reply, &'static str> {
    Ok(match argv {
        [] | ["status"] => Reply::Status(state.status(host)),
        ["dry-run"] | ["deep"] => Reply::Pending(state.dry_run(host, now)),
        ["quick"] => Reply::Pending(state.quick(host, now)),
        ["track", path, category] if ALLOWED_CATEGORIES.contains(category) => {
            Reply::Tracked(state.track(host, Path::new(path), category, now))
        }
        ["forget", path] => Reply::Forgotten(state.forget(Path::new(path))),
        _ => {
            return Err(
                "Expected status, dry-run, quick, deep, track <path> <category>, or forget <path>",
            )
        }
    })
}
