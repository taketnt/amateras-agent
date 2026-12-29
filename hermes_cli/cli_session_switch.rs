//! Handoff shared by resume, sessions and branch. Hooks are stopped even
//! when the caller has not constructed an agent.
use crate::tools::todo_tool::TodoStore;
use serde_json::Value;

pub trait SessionStore {
    fn cancel_session(&mut self, session: &str);
    fn end_session(&mut self, session: &str, reason: &str) -> Result<(), String>;
}

pub trait Agent {
    fn flush_messages(&mut self, history: &[Value]) -> Result<(), String>;
    fn save_prepared_compaction(&mut self);
    fn set_session_id(&mut self, session: &str);
    fn reset_session_state(&mut self);
    fn set_last_flushed_index(&mut self, _index: usize) {}
    fn todo_store(&mut self) -> Option<&mut TodoStore> {
        None
    }
    fn invalidate_system_prompt(&mut self) {}
    fn on_session_switch(
        &mut self,
        _session: &str,
        _parent: &str,
        _reset: bool,
        _reason: &str,
    ) -> Result<(), String> {
        Ok(())
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct HandoffWarnings {
    pub flush_failed: bool,
    pub end_failed: bool,
}

pub fn end_current_session(
    store: &mut dyn SessionStore,
    agent: Option<&mut dyn Agent>,
    session_id: &str,
    history: &[Value],
    reason: &str,
) -> HandoffWarnings {
    store.cancel_session(session_id);
    let flush_failed = agent.is_some_and(|agent| agent.flush_messages(history).is_err());
    let end_failed = store.end_session(session_id, reason).is_err();
    HandoffWarnings {
        flush_failed,
        end_failed,
    }
}

/// The caller supplies the new session history after the switch succeeds.
/// Memory notification is best-effort and must not reset the provider.
pub fn sync_agent_to_session(
    agent: Option<&mut dyn Agent>,
    session_id: &str,
    parent_session_id: Option<&str>,
    reason: &str,
    history: &[Value],
) {
    let Some(agent) = agent else {
        return;
    };
    agent.save_prepared_compaction();
    agent.set_session_id(session_id);
    agent.reset_session_state();
    agent.set_last_flushed_index(history.len());
    if let Some(store) = agent.todo_store() {
        *store = TodoStore::default();
    }
    agent.invalidate_system_prompt();
    let _ = agent.on_session_switch(session_id, parent_session_id.unwrap_or(""), false, reason);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, rc::Rc};

    #[derive(Clone, Default)]
    struct Log(Rc<RefCell<Vec<String>>>);

    impl Log {
        fn record(&self, action: &str) {
            self.0.borrow_mut().push(action.into());
        }
    }

    impl SessionStore for Log {
        fn cancel_session(&mut self, _: &str) {
            self.record("cancel");
        }
        fn end_session(&mut self, _: &str, _: &str) -> Result<(), String> {
            self.record("end");
            Err("db".into())
        }
    }

    impl Agent for Log {
        fn flush_messages(&mut self, _: &[Value]) -> Result<(), String> {
            self.record("flush");
            Err("db".into())
        }
        fn save_prepared_compaction(&mut self) {
            self.record("save");
        }
        fn set_session_id(&mut self, id: &str) {
            self.record(id);
        }
        fn reset_session_state(&mut self) {
            self.record("reset");
        }
        fn set_last_flushed_index(&mut self, index: usize) {
            assert_eq!(index, 1);
            self.record("index");
        }
        fn invalidate_system_prompt(&mut self) {
            self.record("invalidate");
        }
        fn on_session_switch(
            &mut self,
            id: &str,
            parent: &str,
            reset: bool,
            reason: &str,
        ) -> Result<(), String> {
            assert_eq!((id, parent, reset, reason), ("new", "old", false, "branch"));
            self.record("notify");
            Err("notification failed".into())
        }
    }

    #[test]
    fn best_effort_persistence_keeps_order_and_lineage() {
        let mut store = Log::default();
        let mut agent = store.clone();
        let warning = end_current_session(&mut store, Some(&mut agent), "old", &[], "branch");
        assert!(warning.flush_failed && warning.end_failed);
        sync_agent_to_session(
            Some(&mut agent),
            "new",
            Some("old"),
            "branch",
            &[Value::Null],
        );
        assert_eq!(
            *store.0.borrow(),
            [
                "cancel",
                "flush",
                "end",
                "save",
                "new",
                "reset",
                "index",
                "invalidate",
                "notify"
            ]
        );
    }
}
