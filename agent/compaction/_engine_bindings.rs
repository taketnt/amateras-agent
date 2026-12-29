use crate::agent::context_engine::{contract::ContextEngine, host::DeferredEngineNotice};
use std::path::Path;

pub fn context_engine_persistence<T>(accepts_persistence: bool, persistence: &T) -> Option<&T> {
    accepts_persistence.then_some(persistence)
}

#[derive(Default)]
pub struct SessionBinding<T> {
    plugin: Option<T>,
}
impl<T> SessionBinding<T> {
    pub fn new() -> Self {
        Self { plugin: None }
    }
    pub fn context_engine_session_db<'a, E>(
        &'a mut self,
        original: &'a T,
        plugin_profile: Option<&Path>,
        read_only: bool,
        open: impl FnOnce(&Path, bool) -> Result<T, E>,
    ) -> Result<&'a T, E> {
        let Some(profile) = plugin_profile else {
            return Ok(original);
        };
        if self.plugin.is_none() {
            self.plugin = Some(open(&profile.join("state.db"), read_only)?);
        }
        Ok(self.plugin.as_ref().unwrap())
    }
    pub fn close_context_engine_session_db<E>(
        &mut self,
        close: impl FnOnce(T) -> Result<(), E>,
    ) -> Result<(), E> {
        if let Some(db) = self.plugin.take() {
            close(db)?;
        }
        Ok(())
    }
}

pub struct Rotation<'a> {
    pub new_session_id: &'a str,
    pub old_session_id: &'a str,
    pub platform: Option<&'a str>,
    pub conversation_id: Option<&'a str>,
}

pub fn notify_context_engine_compression_complete(
    engine: &dyn ContextEngine,
    event: &Rotation<'_>,
    relay: impl FnOnce(&str, &str) -> Result<(), String>,
) -> bool {
    if relay(event.new_session_id, event.old_session_id).is_err() {
        eprintln!("relay segment rotation notification failed");
    }
    engine
        .on_session_start(
            event.new_session_id,
            "compression",
            event.old_session_id,
            event.platform.filter(|s| !s.is_empty()).unwrap_or("cli"),
            event.conversation_id,
        )
        .unwrap_or(false)
}

pub fn queue_context_engine_compression_notification<'a>(
    pending: &mut Option<DeferredEngineNotice<'a>>,
    notify: impl FnOnce() -> bool + 'a,
) -> Result<(), &'static str> {
    if pending.is_some() {
        return Err("a compression notification is already pending");
    }
    let mut notice = DeferredEngineNotice::default();
    notice.notify = Some(Box::new(notify));
    *pending = Some(notice);
    Ok(())
}

pub fn finalize_context_engine_compression_notification(
    pending: &mut Option<DeferredEngineNotice<'_>>,
    committed: bool,
    session_id: &str,
) -> bool {
    pending
        .take()
        .is_some_and(|event| event.settle(committed, session_id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::context_engine::{contract::*, host::*};
    use std::cell::RefCell;

    #[derive(Default)]
    struct Observer(RefCell<Vec<String>>);
    impl ContextEngine for Observer {
        fn on_compaction_ended(&self, event: &CompactionEnded) -> Result<(), String> {
            self.0
                .borrow_mut()
                .push(format!("{}:{}", event.session_id, event.committed));
            Ok(())
        }
        fn on_session_start(
            &self,
            new_id: &str,
            reason: &str,
            old: &str,
            platform: &str,
            _: Option<&str>,
        ) -> Result<bool, String> {
            self.0
                .borrow_mut()
                .push(format!("{old}-{new_id}:{reason}:{platform}"));
            Ok(true)
        }
    }

    #[test]
    fn notice_settles_once_after_history_transaction() {
        for committed in [false, true] {
            let engine = Observer::default();
            let rotation = Rotation {
                new_session_id: "child",
                old_session_id: "root",
                platform: None,
                conversation_id: None,
            };
            let mut pending = None;
            queue_context_engine_compression_notification(&mut pending, || {
                notify_context_engine_compression_complete(&engine, &rotation, |_, _| {
                    Err("offline".into())
                })
            })
            .unwrap();
            assert!(queue_context_engine_compression_notification(&mut pending, || false).is_err());
            let mut state = CompactionLifecycle::new(true, true);
            state.attempt = Some(start_engine_attempt(
                &engine,
                CompactionStarted {
                    attempt_id: "a".into(),
                    owner: read_owner(Some("root"), None, "cli", 0, ""),
                    trigger: "manual".into(),
                    messages: vec![],
                    approx_tokens: None,
                    focus_topic: None,
                },
            ));
            state.committed = true;
            state.complete("child", &mut pending, false, || {});
            state.complete("child", &mut pending, true, || {
                panic!("duplicate completion")
            });
            assert!(engine.0.borrow().is_empty());
            assert_eq!(
                finalize_context_engine_compression_notification(&mut pending, committed, "child"),
                committed
            );
            assert!(!finalize_context_engine_compression_notification(
                &mut pending,
                true,
                "child"
            ));
            if committed {
                assert_eq!(
                    *engine.0.borrow(),
                    ["root-child:compression:cli", "child:true"]
                );
            } else {
                assert_eq!(*engine.0.borrow(), ["child:false"]);
            }
        }
    }

    #[test]
    fn plugin_db_opened_once_and_detached_before_close() {
        let mut db = SessionBinding::new();
        let dir = Path::new("profile");
        for _ in 0..2 {
            let value = db
                .context_engine_session_db(&0, Some(dir), true, |path, ro| {
                    assert_eq!(path, dir.join("state.db"));
                    assert!(ro);
                    Ok::<_, ()>(1)
                })
                .unwrap();
            assert_eq!(*value, 1);
        }
        assert!(db.close_context_engine_session_db(|_| Err(())).is_err());
        db.close_context_engine_session_db::<()>(|_| panic!("already closed"))
            .unwrap();
    }
}
