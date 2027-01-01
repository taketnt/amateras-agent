//! Parse the exact command form before consulting an explicitly authorized host.
use super::goals::{manager::GoalManager, rotation::Result};
use serde_json::Value;
use sha2::{Digest, Sha256};
fn parts(s: &str) -> (&str, &str) {
    s.trim()
        .split_once(char::is_whitespace)
        .map_or((s.trim(), ""), |(a, b)| (a, b.trim()))
}
pub fn is_subgoal_form(s: &str) -> bool {
    matches!(
        parts(s).0.to_ascii_lowercase().as_str(),
        "add" | "remove" | "subgoals"
    )
}
pub fn is_goal_control(s: &str) -> bool {
    matches!(
        s.trim().to_ascii_lowercase().as_str(),
        "" | "clear" | "stop" | "done"
    ) || matches!(
        parts(s).0.to_ascii_lowercase().as_str(),
        "resume"
            | "continue"
            | "unpause"
            | "pause"
            | "status"
            | "show"
            | "unwait"
            | "subgoals"
            | "wait"
            | "gate"
            | "add"
            | "remove"
    )
}
pub fn resume_token(state: &Value, prompt: &str) -> String {
    let stamp = |k: &str| state[k].as_f64().unwrap_or_default();
    format!(
        "{:?}:{:?}:{}:{:x}",
        stamp("created_at"),
        stamp("resumed_at"),
        prompt.chars().count(),
        Sha256::digest(prompt.as_bytes())
    )
}
fn decimal(s: &str) -> bool {
    let digits = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
    s.split_once('.')
        .map_or_else(|| digits(s), |(a, b)| digits(a) && digits(b))
}
fn references(prefix: &str) -> bool {
    prefix.is_empty()
        || prefix.strip_suffix("\n\n").is_some_and(|p| {
            p.split('\n').all(|line| {
                line.strip_prefix('@')
                    .and_then(|s| s.split_once(':'))
                    .is_some_and(|(label, value)| {
                        !label.is_empty()
                            && !value.is_empty()
                            && label.chars().all(|c| c.is_alphanumeric() || c == '_')
                    })
            })
        })
}
pub fn refresh_resume(
    state: Option<&Value>,
    text: &str,
    token: &str,
    media: bool,
    next: impl FnOnce() -> Option<String>,
) -> Option<String> {
    let fields: Vec<_> = token.split(':').collect();
    let [created, resumed, length, digest] = fields.as_slice() else {
        return Some(text.into());
    };
    if !decimal(created)
        || !decimal(resumed)
        || length.len() > 9
        || length.starts_with('0')
        || !length.bytes().all(|b| b.is_ascii_digit())
    {
        return Some(text.into());
    }
    let Some(index) = length
        .parse::<usize>()
        .ok()
        .and_then(|n| n.checked_sub(1))
        .and_then(|i| text.char_indices().rev().nth(i))
        .map(|(i, _)| i)
    else {
        return Some(text.into());
    };
    let (prefix, generated) = text.split_at(index);
    if !references(prefix) || format!("{:x}", Sha256::digest(generated.as_bytes())) != *digest {
        return Some(text.into());
    }
    if state.is_some_and(|s| resume_token(s, generated) == token) {
        if let Some(prompt) = next().filter(|s| !s.is_empty()) {
            return Some(format!("{prefix}{prompt}"));
        }
    }
    if !prefix.is_empty() {
        return Some(prefix.trim_end_matches("\n\n").into());
    }
    media.then(|| "What's in this attachment?".into())
}
#[derive(Debug, PartialEq)]
pub enum Action<'a> {
    Status,
    Show,
    Pause,
    Resume(Option<i64>),
    Clear,
    Unwait,
    Wait(u32, &'a str),
    Subgoals,
    Add(&'a str),
    Remove(usize),
    RemoveAll,
    Gates,
    GateAdd {
        command: &'a str,
        freeze: Vec<&'a str>,
    },
    GateRemove(usize),
    GateClear,
    Set(&'a str),
    Draft(&'a str),
}
fn index(s: &str) -> Result<usize> {
    s.parse::<usize>()
        .ok()
        .filter(|n| *n > 0)
        .ok_or("expected positive index")
}
fn gate(s: &str, allow: impl FnOnce() -> bool) -> Result<Action<'_>> {
    let (verb, mut arg) = parts(s);
    match verb.to_ascii_lowercase().as_str() {
        "" | "list" if arg.is_empty() => Ok(Action::Gates),
        "clear" if arg.is_empty() => Ok(Action::GateClear),
        "remove" | "rm" => Ok(Action::GateRemove(index(arg)?)),
        "add" if !arg.is_empty() => {
            if !allow() {
                return Err("gate creation requires permission");
            }
            let mut freeze = vec![];
            while let Some(tail) = arg.strip_prefix("--freeze") {
                let Some(rest) = tail
                    .strip_prefix('=')
                    .or_else(|| tail.strip_prefix(char::is_whitespace).map(str::trim_start))
                else {
                    break;
                };
                if let Some(c @ ('\'' | '"')) = rest.chars().next() {
                    let (path, after) = rest[1..].split_once(c).ok_or("unclosed freeze path")?;
                    if path.is_empty() {
                        return Err("empty freeze path");
                    }
                    freeze.push(path);
                    arg = after.trim_start();
                } else {
                    let (paths, after) = parts(rest);
                    for path in paths.split(',') {
                        if path.is_empty() {
                            return Err("empty freeze path");
                        }
                        freeze.push(path);
                    }
                    arg = after;
                }
            }
            if arg.is_empty() {
                return Err("empty gate command");
            }
            Ok(Action::GateAdd {
                command: arg,
                freeze,
            })
        }
        _ => Err("invalid gate command"),
    }
}
pub fn parse_command(s: &str, authorize_gate: impl FnOnce() -> bool) -> Result<Action<'_>> {
    let s = s.trim();
    let (verb, arg) = parts(s);
    Ok(match verb.to_ascii_lowercase().as_str() {
        "--" if arg.is_empty() => return Err("empty goal"),
        "--" => Action::Set(arg),
        "" | "status" => Action::Status,
        "show" => Action::Show,
        "pause" => Action::Pause,
        "resume" | "continue" | "unpause" => {
            let digits = arg.strip_prefix(['+', '-']).unwrap_or(arg);
            let n = if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
                Some(
                    arg.parse::<i64>()
                        .ok()
                        .filter(|n| (1..=1000).contains(n))
                        .ok_or("expected 1-1000 turns")?,
                )
            } else {
                None
            };
            Action::Resume(n)
        }
        "clear" | "stop" | "done" if arg.is_empty() => Action::Clear,
        "unwait" => Action::Unwait,
        "wait" => {
            let (pid, reason) = parts(arg);
            Action::Wait(
                pid.parse::<u32>()
                    .ok()
                    .filter(|n| *n > 0)
                    .ok_or("invalid pid")?,
                reason,
            )
        }
        "subgoals" => Action::Subgoals,
        "add" if arg.is_empty() => return Err("empty criterion"),
        "add" => Action::Add(arg),
        "remove" if arg.eq_ignore_ascii_case("all") => Action::RemoveAll,
        "remove" => Action::Remove(index(arg)?),
        "gate" => gate(arg, authorize_gate)?,
        "draft" => Action::Draft(arg),
        _ => Action::Set(s),
    })
}
/// The host owns the new-goal transaction, gate snapshot, draft and prompt rendering.
pub trait CommandHost {
    fn allow_gate(&self) -> bool;
    fn pid_alive(&self, pid: u32) -> bool;
    fn apply(&mut self, manager: &mut GoalManager, action: Action<'_>) -> Result<String>;
}
pub fn dispatch_goal_command(
    mgr: &mut GoalManager,
    s: &str,
    now: f64,
    host: &mut impl CommandHost,
) -> Result<String> {
    let action = parse_command(s, || host.allow_gate())?;
    let mut staged = mgr.clone();
    match action {
        Action::Pause => staged.pause("user-paused"),
        Action::Resume(n) => staged.resume(now, None, n)?,
        Action::Clear => staged.clear(),
        Action::Unwait => staged.stop_waiting(),
        Action::Wait(pid, reason) => staged.wait_on(now, pid, reason, |p| host.pid_alive(p))?,
        Action::Add(text) => staged.add_subgoal(text)?,
        Action::Remove(i) => staged.remove_subgoal(i)?,
        Action::RemoveAll => staged.clear_subgoals(),
        _ => {}
    }
    let output = host.apply(&mut staged, action)?;
    *mgr = staged;
    Ok(output)
}
crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct GoalCommandResult {
        output: String,
        prompt: Option<String> => null,
        kickoff: bool => false,
        clear_pending: Option<String> => null,
        error: bool => false,
    }
}

crate::native::patterns::compiled!(TURN_COUNT_PATTERN, r#"\A(?:[+-]?\d+)\z"#);

pub const MAX_CONTINUE_TURNS: usize = 1000;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn commands_are_unambiguous() {
        assert_eq!(
            parse_command("stop the worker", || false),
            Ok(Action::Set("stop the worker"))
        );
        assert_eq!(
            parse_command("-- pause the cron", || false),
            Ok(Action::Set("pause the cron"))
        );
        assert!(parse_command("continue -1", || false).is_err());
        assert!(parse_command("gate add cmd", || false).is_err());
        assert_eq!(
            parse_command("gate add --freeze 'a b' --freeze=x,y test", || true),
            Ok(Action::GateAdd {
                command: "test",
                freeze: vec!["a b", "x", "y"]
            })
        );
    }
    #[test]
    fn stale_suffix_keeps_user_edits() {
        let d = json!({"created_at":2.0,"resumed_at":3.0});
        let token = resume_token(&d, "続行");
        assert_eq!(refresh_resume(None, "続行", &token, false, || None), None);
        assert_eq!(
            refresh_resume(None, "確認 続行", &token, false, || None).as_deref(),
            Some("確認 続行")
        );
        assert_eq!(
            refresh_resume(Some(&d), "@file:path\n\n続行", &token, false, || Some(
                "更新".into()
            ))
            .as_deref(),
            Some("@file:path\n\n更新")
        );
    }
}
