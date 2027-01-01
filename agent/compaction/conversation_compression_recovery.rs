//! Recover a session closed by an older compactor. No new session is published.
use super::{
    _engine_bindings::{notify_context_engine_compression_complete, Rotation},
    conversation_compression_lease::CompressionLease,
    conversation_compression_store::{read_conversation, ConversationReader},
};
use crate::agent::context_engine::contract::ContextEngine;
use serde_json::Value;
use std::time::Duration;

pub const LEASED_PARENT_POLLS: usize = 20;
pub const LEASED_PARENT_POLL: Duration = Duration::from_millis(50);

/// list_row is a read-only lookup without usage flushing or a prompt join.
/// tip resolves the unique live descendant across all generations. Ambiguous
/// lineages must not choose a child. Reopen must check both the lease and the
/// absence of children in one transaction.
pub trait RecoveryStore: ConversationReader {
    fn list_row(&self, sid: &str) -> Result<Option<Value>, String>;
    fn get_session(&self, sid: &str) -> Result<Option<Value>, String>;
    fn tip(&self, parent: &str) -> Result<Option<String>, String>;
    fn compression_lock_holder(&self, parent: &str) -> Result<Option<String>, String>;
    fn reopen_orphaned_compression(&self, parent: &str) -> Result<bool, String>;
}

#[derive(Default, Debug)]
pub struct RecoveryState {
    pub session_id: String,
    pub platform: Option<String>,
    pub gateway_session_key: Option<String>,
    pub session_db_created: bool,
    pub cached_system_prompt: Option<String>,
    pub last_flushed_db_idx: usize,
    pub flushed_db_message_session_id: Option<String>,
    /// Object positions in the returned transcript, scoped to this adoption.
    /// Never persist process addresses or treat identical text as row identity.
    pub flushed_message_indices: Vec<usize>,
}

#[derive(Clone, Debug)]
pub struct Attempt {
    pub started_at: f64,
    pub seed: Value,
    pub approx_tokens: Option<u64>,
}

pub trait RecoveryHooks {
    /// Transfer outstanding write restrictions before publishing the new binding.
    fn carry_fence(&self, old: &str, new: &str) -> Result<(), String>;
    fn stored_prompt_matches_runtime(&self, child: &str, prompt: &str) -> bool;
    fn build_system_prompt(&self, sid: &str, system_message: &str) -> String;
    fn set_current_session_id(&self, child: &str) -> Result<(), String>;
    /// Apply AMATERAS_SESSION_ID in the host's scoped environment.
    fn session_env_fallback(&self, key: &str, child: &str);
    fn set_log_context(&self, _child: &str) -> Result<(), String> {
        Ok(())
    }
    fn rotate_segment(&self, _old: &str, _new: &str) -> Result<(), String> {
        Ok(())
    }
    fn engine(&self) -> Option<&dyn ContextEngine> {
        None
    }
    fn bind_session_state(&self, _child: &str) -> Result<(), String> {
        Ok(())
    }
    fn memory_switch(
        &self,
        _child: &str,
        _parent: &str,
        _reset: bool,
        _reason: &str,
    ) -> Result<(), String> {
        Ok(())
    }
    fn bypassed(&self, _attempt: &Attempt, _commit_status: &str, _failure_class: &str) {}
    fn warning(&self, message: &str) {
        eprintln!("{message}");
    }
    fn sleep(&self, duration: Duration) {
        std::thread::sleep(duration);
    }
}

pub fn session_was_rotated_by_compression(
    store: &impl RecoveryStore,
    sid: &str,
) -> Result<bool, String> {
    Ok(store
        .list_row(sid)?
        .is_some_and(|row| !row["ended_at"].is_null() && row["end_reason"] == "compression"))
}

pub fn rebind_session_context(hooks: &dyn RecoveryHooks, child: &str) {
    if hooks.set_current_session_id(child).is_err() {
        hooks.session_env_fallback("AMATERAS_SESSION_ID", child);
    }
    let _ = hooks.set_log_context(child);
}

pub fn reopen_orphaned_parent(store: &impl RecoveryStore, hooks: &dyn RecoveryHooks, sid: &str) {
    match store.reopen_orphaned_compression(sid) {
        Ok(true) => hooks.warning(&format!("Reopened orphaned compression session {sid}")),
        Ok(false) => (),
        Err(_) => hooks.warning(&format!(
            "Could not reopen orphaned compression session {sid}"
        )),
    }
}

pub fn adopt_live_compression_child(
    agent: &mut RecoveryState,
    store: &impl RecoveryStore,
    parent: &str,
    hooks: &dyn RecoveryHooks,
) -> Result<Option<Vec<Value>>, String> {
    let Some(child) = store.tip(parent)?.filter(|s| !s.is_empty() && s != parent) else {
        return Ok(None);
    };
    let Some(row) = store
        .get_session(&child)?
        .filter(|r| r.is_object() && r["ended_at"].is_null())
    else {
        return Ok(None);
    };
    let recovered = read_conversation(store, &child, false)?;
    if recovered.is_empty() || store.tip(parent)?.as_deref() != Some(child.as_str()) {
        return Ok(None);
    }
    hooks.carry_fence(parent, &child)?;
    agent.session_id.clone_from(&child);
    rebind_session_context(hooks, &child);
    if hooks.rotate_segment(parent, &child).is_err() {
        hooks.warning("Shared metrics handoff failed");
    }
    agent.session_db_created = true;
    agent.cached_system_prompt = row["system_prompt"]
        .as_str()
        .filter(|s| !s.is_empty() && hooks.stored_prompt_matches_runtime(&child, s))
        .map(str::to_owned);
    agent.last_flushed_db_idx = recovered.len();
    agent.flushed_db_message_session_id = Some(child.clone());
    agent.flushed_message_indices = recovered
        .iter()
        .enumerate()
        .filter_map(|(i, row)| row.is_object().then_some(i))
        .collect();
    if let Some(engine) = hooks.engine() {
        let rotation = Rotation {
            new_session_id: &child,
            old_session_id: parent,
            platform: agent.platform.as_deref(),
            conversation_id: agent.gateway_session_key.as_deref(),
        };
        // Metrics were transferred with the fence above, exactly once.
        notify_context_engine_compression_complete(engine, &rotation, |_, _| Ok(()));
    } else if hooks.bind_session_state(&child).is_err() {
        hooks.warning("Context engine compression-child bind failed");
    }
    if hooks
        .memory_switch(&child, parent, false, "compression")
        .is_err()
    {
        hooks.warning("Memory manager compression-child adoption failed");
    }
    Ok(Some(recovered))
}

/// Turn-start recovery. Poll only while a publisher still holds the old parent.
pub fn recover_rotated_compression_session(
    agent: &mut RecoveryState,
    store: Option<&impl RecoveryStore>,
    hooks: &dyn RecoveryHooks,
) -> Option<Vec<Value>> {
    let store = store?;
    let sid = agent.session_id.clone();
    if sid.is_empty() {
        return None;
    }
    let result = (|| -> Result<Option<Vec<Value>>, String> {
        if !session_was_rotated_by_compression(store, &sid)? {
            return Ok(None);
        }
        for attempt in 0..=LEASED_PARENT_POLLS {
            if let Some(rows) = adopt_live_compression_child(agent, store, &sid, hooks)? {
                return Ok(Some(rows));
            }
            if store
                .compression_lock_holder(&sid)?
                .is_none_or(|s| s.is_empty())
            {
                reopen_orphaned_parent(store, hooks, &sid);
                break;
            }
            if attempt < LEASED_PARENT_POLLS {
                hooks.sleep(LEASED_PARENT_POLL);
            }
        }
        Ok(None)
    })();
    result.unwrap_or_else(|_| {
        hooks.warning(&format!("Compression session recovery failed for {sid}"));
        None
    })
}

/// None permits a normal summary. Some returns a transcript and prompt to use
/// immediately, without summarizing a closed or unreadable parent.
pub fn adopt_if_parent_rotated(
    agent: &mut RecoveryState,
    store: Option<&impl RecoveryStore>,
    lease: &mut CompressionLease,
    messages: &[Value],
    system_message: &str,
    attempt: &Attempt,
    hooks: &dyn RecoveryHooks,
) -> Result<Option<(Vec<Value>, String)>, String> {
    let Some(store) = store else { return Ok(None) };
    let sid = lease.session_id().to_owned();
    if sid.is_empty() {
        return Ok(None);
    }
    let (rows, status, failure) = match session_was_rotated_by_compression(store, &sid) {
        Ok(false) => return Ok(None),
        Err(_) => {
            hooks.warning(&format!(
                "Session ownership lookup failed for {sid}; skipping compression"
            ));
            (None, "aborted", "session_ownership_unreadable")
        }
        Ok(true) => {
            let result = adopt_live_compression_child(agent, store, &sid, hooks);
            let rows = match result {
                Ok(rows) => rows,
                Err(error) => {
                    lease.release();
                    return Err(error);
                }
            };
            (rows, "skipped", "session_ownership_lost")
        }
    };
    lease.release();
    hooks.bypassed(attempt, status, failure);
    if status == "skipped" {
        if rows.is_some() {
            hooks.warning(&format!(
                "Closed session {sid} adopted live child {}",
                agent.session_id
            ));
        } else {
            hooks.warning(&format!(
                "No unique live continuation for closed session {sid}"
            ));
        }
    }
    let prompt = agent
        .cached_system_prompt
        .as_ref()
        .filter(|s| !s.is_empty())
        .cloned()
        .unwrap_or_else(|| hooks.build_system_prompt(&agent.session_id, system_message));
    Ok(Some((rows.unwrap_or_else(|| messages.to_vec()), prompt)))
}

crate::native::inputs::fields! {
    @module result_inputs;
    Session {
        end_reason,
        ended_at,
    }
}

pub const LEASED_PARENT_POLL_SECONDS: f64 = 0.05;

crate::native::inputs::fields! {
    @module option_inputs;
    Child {
        ended_at,
        system_prompt,
    }
}

crate::native::inputs::checks! {
    Child {
        ended_at_is_not_null ["ended_at"] ne => null,
    }
    Session {
        end_reason_is_compression ["end_reason"] eq => "compression",
        ended_at_is_not_null ["ended_at"] ne => null,
    }
}

#[cfg(test)]
mod tests {
    use super::super::conversation_compression_lease::Lifecycle;
    use super::*;
    use serde_json::json;
    use std::{
        cell::{Cell, RefCell},
        sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        },
    };

    #[derive(Default)]
    struct Host {
        mode: &'static str,
        tips: Cell<usize>,
        sleeps: Cell<usize>,
        reopened: Cell<bool>,
        events: RefCell<Vec<String>>,
    }

    impl ConversationReader for Host {
        fn active_watermark(&self, _: &str) -> Result<Option<i64>, String> {
            unreachable!()
        }
        fn read_conversation(
            &self,
            sid: &str,
            include_row_ids: bool,
        ) -> Result<Vec<Value>, String> {
            assert_eq!(sid, "tip");
            assert!(!include_row_ids);
            match self.mode {
                "empty" => Ok(vec![]),
                "read_error" => Err("read failed".into()),
                _ => Ok(vec![json!({"role":"user","content":"new"})]),
            }
        }
    }
    impl RecoveryStore for Host {
        fn list_row(&self, sid: &str) -> Result<Option<Value>, String> {
            assert_eq!(sid, "root");
            match self.mode {
                "lookup_error" => Err("unavailable".into()),
                "live" => Ok(Some(json!({"ended_at":null,"end_reason":"compression"}))),
                "ended" => Ok(Some(json!({"ended_at":42,"end_reason":"manual"}))),
                _ => Ok(Some(json!({"ended_at":0,"end_reason":"compression"}))),
            }
        }
        fn tip(&self, parent: &str) -> Result<Option<String>, String> {
            assert_eq!(parent, "root");
            self.tips.set(self.tips.get() + 1);
            let child = match self.mode {
                "leased" | "orphan" => return Ok(None),
                "publish" if self.sleeps.get() < 2 => return Ok(None),
                "moved" if self.tips.get() > 1 => "other",
                "cycle" => "root",
                _ => "tip",
            };
            Ok(Some(child.into()))
        }
        fn get_session(&self, sid: &str) -> Result<Option<Value>, String> {
            assert_eq!(sid, "tip");
            if self.mode == "closed" {
                return Ok(Some(json!({"ended_at":9})));
            }
            Ok(Some(json!({"system_prompt":"child prompt"})))
        }
        fn compression_lock_holder(&self, _: &str) -> Result<Option<String>, String> {
            Ok(matches!(self.mode, "leased" | "publish").then(|| "writer".into()))
        }
        fn reopen_orphaned_compression(&self, _: &str) -> Result<bool, String> {
            assert!(!matches!(self.mode, "leased" | "publish"));
            self.reopened.set(self.mode == "orphan");
            Ok(self.reopened.get())
        }
    }
    impl ContextEngine for Host {
        fn on_session_start(
            &self,
            new: &str,
            reason: &str,
            previous: &str,
            platform: &str,
            conversation: Option<&str>,
        ) -> Result<bool, String> {
            assert_eq!(
                (new, reason, previous, platform, conversation),
                ("tip", "compression", "root", "cli", Some("thread"))
            );
            self.events.borrow_mut().push("start".into());
            Err("optional engine unavailable".into())
        }
    }
    impl RecoveryHooks for Host {
        fn carry_fence(&self, parent: &str, child: &str) -> Result<(), String> {
            assert_eq!((parent, child), ("root", "tip"));
            if self.mode == "denied" {
                return Err("fence".into());
            }
            self.events.borrow_mut().push("fence".into());
            Ok(())
        }
        fn stored_prompt_matches_runtime(&self, _: &str, _: &str) -> bool {
            self.mode != "rebuild"
        }
        fn build_system_prompt(&self, sid: &str, _: &str) -> String {
            format!("rebuilt {sid}")
        }
        fn set_current_session_id(&self, _: &str) -> Result<(), String> {
            Err("no context".into())
        }
        fn session_env_fallback(&self, key: &str, child: &str) {
            assert_eq!((key, child), ("AMATERAS_SESSION_ID", "tip"));
            self.events.borrow_mut().push("context".into());
        }
        fn rotate_segment(&self, _: &str, _: &str) -> Result<(), String> {
            self.events.borrow_mut().push("metrics".into());
            Ok(())
        }
        fn engine(&self) -> Option<&dyn ContextEngine> {
            if self.mode == "rebuild" {
                None
            } else {
                Some(self)
            }
        }
        fn bind_session_state(&self, _: &str) -> Result<(), String> {
            self.events.borrow_mut().push("bind".into());
            Ok(())
        }
        fn memory_switch(
            &self,
            new: &str,
            old: &str,
            reset: bool,
            reason: &str,
        ) -> Result<(), String> {
            assert_eq!(
                (new, old, reset, reason),
                ("tip", "root", false, "compression")
            );
            self.events.borrow_mut().push("memory".into());
            Ok(())
        }
        fn sleep(&self, d: Duration) {
            assert_eq!(d, Duration::from_millis(50));
            self.sleeps.set(self.sleeps.get() + 1);
        }
        fn bypassed(&self, attempt: &Attempt, status: &str, failure: &str) {
            assert_eq!(attempt.approx_tokens, Some(8));
            self.events.borrow_mut().push(format!("{status}/{failure}"));
        }
        fn warning(&self, _: &str) {}
    }
    fn state() -> RecoveryState {
        RecoveryState {
            session_id: "root".into(),
            cached_system_prompt: Some("parent".into()),
            gateway_session_key: Some("thread".into()),
            ..Default::default()
        }
    }

    #[test]
    fn adoption_waits_for_publication_and_transfers_context_once() {
        let host = Host {
            mode: "publish",
            ..Default::default()
        };
        let mut agent = state();
        let rows = recover_rotated_compression_session(&mut agent, Some(&host), &host).unwrap();
        assert_eq!(rows[0]["content"], "new");
        assert_eq!(host.sleeps.get(), 2);
        assert_eq!(agent.session_id, "tip");
        assert!(agent.session_db_created);
        assert_eq!(agent.cached_system_prompt.as_deref(), Some("child prompt"));
        assert_eq!(agent.last_flushed_db_idx, 1);
        assert_eq!(agent.flushed_message_indices, [0]);
        assert_eq!(agent.flushed_db_message_session_id.as_deref(), Some("tip"));
        assert_eq!(
            host.events.borrow().as_slice(),
            ["fence", "context", "metrics", "start", "memory"]
        );
    }

    #[test]
    fn poll_budget_and_orphan_reopen_are_mutually_exclusive() {
        for mode in ["leased", "orphan", "live", "ended"] {
            let host = Host {
                mode,
                ..Default::default()
            };
            assert!(
                recover_rotated_compression_session(&mut state(), Some(&host), &host).is_none()
            );
            assert_eq!(host.reopened.get(), mode == "orphan");
            assert_eq!(host.sleeps.get(), if mode == "leased" { 20 } else { 0 });
            assert_eq!(
                host.tips.get(),
                match mode {
                    "leased" => 21,
                    "orphan" => 1,
                    _ => 0,
                }
            );
        }
    }

    #[test]
    fn incomplete_or_superseded_children_leave_the_parent_untouched() {
        for mode in [
            "lookup_error",
            "cycle",
            "moved",
            "closed",
            "empty",
            "read_error",
            "denied",
        ] {
            let host = Host {
                mode,
                ..Default::default()
            };
            let mut agent = state();
            assert!(recover_rotated_compression_session(&mut agent, Some(&host), &host).is_none());
            assert_eq!(agent.session_id, "root");
            assert_eq!(agent.cached_system_prompt.as_deref(), Some("parent"));
            assert!(host.events.borrow().is_empty());
        }
    }

    #[derive(Default)]
    struct Life(AtomicUsize);
    impl Lifecycle for Life {
        fn status_emitted(&self) -> bool {
            false
        }
        fn complete(&self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
        fn clear_holder_if_current(&self, _: &str) {}
    }
    #[test]
    fn under_lease_closed_or_unreadable_parents_never_enter_summary() {
        for mode in ["rebuild", "lookup_error", "live", "orphan", "read_error"] {
            let host = Host {
                mode,
                ..Default::default()
            };
            let lifecycle = Arc::new(Life::default());
            let mut lease =
                CompressionLease::acquire(None, "root", "", 0., None, None, lifecycle.clone())
                    .unwrap()
                    .unwrap();
            let attempt = Attempt {
                started_at: 1.,
                seed: Value::Null,
                approx_tokens: Some(8),
            };
            let result = adopt_if_parent_rotated(
                &mut state(),
                Some(&host),
                &mut lease,
                &[json!({"content":"old"})],
                "system",
                &attempt,
                &host,
            );
            assert_eq!(
                lifecycle.0.load(Ordering::SeqCst),
                if mode == "live" { 0 } else { 1 }
            );
            if mode == "read_error" {
                assert!(result.is_err());
                continue;
            }
            if mode == "live" {
                assert!(result.unwrap().is_none());
                continue;
            }
            let (rows, prompt) = result.unwrap().unwrap();
            let telemetry = if mode == "lookup_error" {
                "aborted/session_ownership_unreadable"
            } else {
                "skipped/session_ownership_lost"
            };
            assert_eq!(
                host.events.borrow().last().map(String::as_str),
                Some(telemetry)
            );
            assert!(!host.reopened.get());
            if mode == "rebuild" {
                assert_eq!(prompt, "rebuilt tip");
                assert_eq!(rows[0]["content"], "new");
                assert!(host.events.borrow().iter().any(|e| e == "bind"));
            } else {
                assert_eq!(prompt, "parent");
                assert_eq!(rows[0]["content"], "old");
            }
        }
    }
}
