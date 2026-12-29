use crate::{
    gateway::session_context::SessionContext, terminal_backends::terminal_scope::TerminalScope,
};
use std::path::PathBuf;

fn clean_cwd(raw: &str) -> &str {
    let path = raw.trim();
    if matches!(
        path.to_ascii_lowercase().as_str(),
        "" | "." | "./" | "auto" | "cwd"
    ) {
        ""
    } else {
        path
    }
}

pub struct RelayScope<'a> {
    pub session: &'a SessionContext,
    pub agent_cwd: &'a str,
    pub terminal: Option<&'a TerminalScope>,
}

/// Never fall back to the gateway's working directory for remote sessions.
pub fn resolve_relay_scope_cwds(
    scope: &RelayScope<'_>,
    task_id: &str,
    session_id: &str,
    platform: &str,
    mut recorded: impl FnMut(&str) -> Option<String>,
    local: impl FnOnce() -> Option<PathBuf>,
) -> (String, String) {
    let mut lookup = |key: &str| {
        if key.is_empty() {
            return String::new();
        }
        recorded(key)
            .map(|s| clean_cwd(&s).to_owned())
            .unwrap_or_default()
    };
    let task = lookup(task_id);
    let mut session = clean_cwd(scope.session.cwd()).to_owned();
    let key = scope.session.bound_session_key();
    if session.is_empty() {
        session = lookup(key);
    }
    if session.is_empty() && key != session_id {
        session = lookup(session_id);
    }
    if session.is_empty() {
        session = clean_cwd(scope.agent_cwd).to_owned();
    }
    if session.is_empty() {
        let backend = scope
            .terminal
            .map_or("local", |t| t.terminal_env("TERMINAL_ENV", "local"));
        session = clean_cwd(
            scope
                .terminal
                .map_or("", |t| t.terminal_env("TERMINAL_CWD", "")),
        )
        .to_owned();
        if session.is_empty()
            && matches!(platform, "" | "cli")
            && matches!(backend.trim().to_ascii_lowercase().as_str(), "" | "local")
        {
            if let Some(path) = local().and_then(|p| std::path::absolute(p).ok()) {
                session = clean_cwd(&path.to_string_lossy()).to_owned();
            }
        }
    }
    if task.is_empty() {
        return (session.clone(), session);
    }
    if session.is_empty() || matches!(platform, "subagent" | "cron") {
        session.clone_from(&task);
    }
    (session, task)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recorded_turn_and_remote_scope() {
        let ctx = SessionContext::default();
        let scope = RelayScope {
            session: &ctx,
            agent_cwd: " Auto ",
            terminal: None,
        };
        let lookup = |s: &str| Some(format!("remote/{s}"));
        assert_eq!(
            resolve_relay_scope_cwds(&scope, "t", "s", "slack", lookup, || panic!()),
            ("remote/s".into(), "remote/t".into())
        );
        assert_eq!(
            resolve_relay_scope_cwds(&scope, "t", "s", "cron", lookup, || panic!()),
            ("remote/t".into(), "remote/t".into())
        );
        assert_eq!(
            resolve_relay_scope_cwds(&scope, "", "", "remote", lookup, || panic!()),
            (String::new(), String::new())
        );
    }
}
