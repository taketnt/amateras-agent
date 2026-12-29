use super::contract::*;

pub fn read_owner(
    session: Option<&str>,
    parent: Option<&str>,
    platform: &str,
    depth: usize,
    origin: &str,
) -> ContextOwner {
    let role = if origin == "background_review" {
        OwnerRole::BackgroundReview
    } else if depth > 0 || platform == "subagent" {
        OwnerRole::Subagent
    } else {
        OwnerRole::Primary
    };
    ContextOwner {
        session_id: session.unwrap_or_default().into(),
        parent_session_id: parent.map(str::to_owned),
        role,
        delegate_depth: depth,
    }
}

pub fn current_context_length(live: Option<usize>, fallback: Option<usize>) -> Option<usize> {
    live.filter(|&n| n > 0).or(fallback)
}

pub fn observe_turn(engine: &dyn ContextEngine, turn: &TurnSnapshot) {
    if engine.on_turn_snapshot(turn).is_err() {
        eprintln!("context engine failed to observe completed turn");
    }
}

pub struct EngineAttempt<'a> {
    engine: &'a dyn ContextEngine,
    started: CompactionStarted,
}

pub fn start_engine_attempt(
    engine: &dyn ContextEngine,
    started: CompactionStarted,
) -> EngineAttempt<'_> {
    if engine.on_compaction_started(&started).is_err() {
        eprintln!("context engine failed to observe compaction start");
    }
    EngineAttempt { engine, started }
}

impl EngineAttempt<'_> {
    fn finish(self, committed: bool, session_id: &str) {
        let event = CompactionEnded {
            started: self.started,
            committed,
            session_id: session_id.into(),
        };
        if self.engine.on_compaction_ended(&event).is_err() {
            eprintln!("context engine failed to observe compaction end");
        }
    }
}

#[derive(Default)]
pub struct DeferredEngineNotice<'a> {
    pub(crate) notify: Option<Box<dyn FnOnce() -> bool + 'a>>,
    attempt: Option<EngineAttempt<'a>>,
}

impl DeferredEngineNotice<'_> {
    pub fn settle(self, committed: bool, session_id: &str) -> bool {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            committed && self.notify.is_some_and(|notify| notify())
        }));
        if let Some(attempt) = self.attempt {
            attempt.finish(committed, session_id);
        }
        result.unwrap_or_else(|e| std::panic::resume_unwind(e))
    }
}

pub struct CompactionLifecycle<'a> {
    pub committed: bool,
    pub history_kept: bool,
    pub status_emitted: bool,
    pub attempt: Option<EngineAttempt<'a>>,
    deferred: bool,
    done: bool,
}
impl<'a> CompactionLifecycle<'a> {
    pub fn new(status_emitted: bool, deferred: bool) -> Self {
        Self {
            status_emitted,
            deferred,
            committed: false,
            history_kept: false,
            attempt: None,
            done: false,
        }
    }
    pub fn complete(
        &mut self,
        session_id: &str,
        pending: &mut Option<DeferredEngineNotice<'a>>,
        force_terminal: bool,
        emit_done: impl FnOnce(),
    ) {
        if self.done {
            return;
        }
        self.done = true;
        if let Some(attempt) = self.attempt.take() {
            let kept = self.history_kept || self.committed;
            if kept && self.deferred {
                pending.get_or_insert_with(Default::default).attempt = Some(attempt);
            } else {
                attempt.finish(kept, session_id);
            }
        }
        if self.status_emitted && (self.committed || force_terminal) {
            emit_done();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn owners_and_budgets() {
        assert_eq!(
            read_owner(None, None, "subagent", 1, "background_review").role,
            OwnerRole::BackgroundReview
        );
        assert_eq!(
            read_owner(None, None, "cli", 1, "").role,
            OwnerRole::Subagent
        );
        assert_eq!(
            read_owner(None, None, "cli", 0, "").role,
            OwnerRole::Primary
        );
        assert_eq!(current_context_length(Some(0), Some(12)), Some(12));
        assert_eq!(current_context_length(Some(15), Some(12)), Some(15));
    }
    #[test]
    fn silent_start_never_emits_completion() {
        let mut lifecycle = CompactionLifecycle::new(false, true);
        lifecycle.committed = true;
        lifecycle.complete("id", &mut None, true, || panic!("no status started"));
    }
}
