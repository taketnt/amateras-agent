//! Explicit, owner-aware shutdown. No background watchdog is started.
use super::{
    cli_abandoned_turn::Conversation,
    cli_session_switch::{Agent, SessionStore},
    lifecycle::{finalize_session, session_end_messages, Lifecycle},
};
use crate::gateway::session_context::SessionContext;
use serde_json::json;
use std::{collections::HashSet, io::Write, time::Duration};

pub fn sync_process_session_id(context: &mut SessionContext, sid: &str) {
    context.set_current_session_id(sid);
}

pub fn exit_watchdog_timeout() -> Option<Duration> {
    let seconds = std::env::var("AMATERAS_EXIT_WATCHDOG_S")
        .ok()
        .and_then(|v| v.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite())
        .unwrap_or(30.0);
    Duration::try_from_secs_f64(seconds)
        .ok()
        .filter(|v| !v.is_zero())
}

pub fn flush_stdio() {
    let _ = std::io::stdout().flush();
    let _ = std::io::stderr().flush();
}

#[derive(Default)]
pub struct Shutdown {
    handed_off: HashSet<String>,
    finalized: HashSet<String>,
    completed: HashSet<String>,
}

#[derive(Debug, Default)]
pub struct Report {
    pub messages: Vec<String>,
    pub failures: Vec<&'static str>,
}

#[derive(Debug, Clone, Copy)]
pub enum Step {
    ClearStatus,
    FlushUsage,
    StopMemory,
    ReleaseSession,
    WaitForCompletions,
    Cleanup,
}

impl Shutdown {
    pub fn hand_off(&mut self, sid: &str) {
        self.handed_off.insert(sid.to_string());
    }

    pub fn should_emit_cleanup_session_finalize(&self, sid: Option<&str>, gateway: bool) -> bool {
        !gateway
            && sid.map_or_else(
                || self.finalized.is_empty(),
                |s| !self.handed_off.contains(s) && !self.finalized.contains(s),
            )
    }

    pub fn notify_session_finalize(
        &mut self,
        host: &dyn Lifecycle,
        sid: &str,
        gateway: bool,
        reason: &str,
    ) -> Result<Vec<String>, String> {
        if !self.should_emit_cleanup_session_finalize(Some(sid), gateway) {
            return Ok(vec![]);
        }
        self.finalized.insert(sid.to_owned());
        let result = finalize_session(
            host,
            &json!({"session_id":sid, "platform":"cli", "reason":reason}),
        )?;
        Ok(session_end_messages(&result))
    }

    pub fn finalize_single_query(
        &mut self,
        cli: &Conversation,
        agent: Option<&mut dyn Agent>,
        store: Option<&mut dyn SessionStore>,
        lifecycle: &dyn Lifecycle,
        gateway: bool,
        mut step: impl FnMut(Step) -> Result<(), String>,
    ) -> Report {
        let sid = cli.session_id.as_str();
        let mut report = Report::default();
        if !self.completed.insert(sid.to_owned()) {
            return report;
        }
        if step(Step::ClearStatus).is_err() {
            report.failures.push("clear_status");
        }
        let local = !gateway && !self.handed_off.contains(sid) && !sid.is_empty();
        if local {
            if let Some(store) = store {
                let failed = agent.is_some_and(|a| a.flush_messages(&cli.history).is_err());
                if failed {
                    report.failures.push("messages");
                }
                if step(Step::FlushUsage).is_err() {
                    report.failures.push("usage");
                }
                if !failed && store.end_session(sid, "cli_close").is_err() {
                    report.failures.push("end_session");
                }
            }
            match self.notify_session_finalize(lifecycle, sid, false, "shutdown") {
                Ok(messages) => report.messages = messages,
                Err(_) => report.failures.push("session_finalize"),
            }
            if step(Step::StopMemory).is_err() {
                report.failures.push("memory");
            }
        }
        for (action, label) in [
            (Step::ReleaseSession, "release"),
            (Step::WaitForCompletions, "completions"),
            (Step::Cleanup, "cleanup"),
        ] {
            if step(action).is_err() {
                report.failures.push(label);
            }
        }
        report
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finalization_belongs_to_one_owner() {
        let mut state = Shutdown::default();
        state.hand_off("child");
        assert!(!state.should_emit_cleanup_session_finalize(Some("child"), false));
        assert!(!state.should_emit_cleanup_session_finalize(Some("gateway"), true));
        assert!(state.should_emit_cleanup_session_finalize(Some("local"), false));
        state.finalized.insert("local".into());
        assert!(!state.should_emit_cleanup_session_finalize(None, false));
        assert!(!state.should_emit_cleanup_session_finalize(Some("local"), false));
    }
}
