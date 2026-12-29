//! Scoped cancellation. Pass a cloned scope explicitly when crossing threads.
use super::interrupt_compat::{request_hard_interrupt, InterruptTarget};
use std::{
    cell::RefCell,
    sync::{Arc, Mutex, MutexGuard},
};
pub const TOOL_REASON_HOST_CANCELLED: &str = "host cancelled the command";
type Target = Arc<dyn InterruptTarget>;
#[derive(Default)]
struct State {
    agents: Vec<(Arc<()>, Target)>,
    reason: Option<(String, Option<String>)>,
}
#[derive(Default, Clone)]
pub struct InterruptScope(Arc<Mutex<State>>);
thread_local! {static CURRENT:RefCell<Option<InterruptScope>>=const{RefCell::new(None)};}
#[must_use]
pub struct Registration {
    key: Arc<()>,
    scope: InterruptScope,
}
impl Drop for Registration {
    fn drop(&mut self) {
        let mut state = self.scope.lock();
        if let Some(i) = state
            .agents
            .iter()
            .position(|(key, _)| Arc::ptr_eq(key, &self.key))
        {
            let removed = state.agents.remove(i);
            drop(state);
            drop(removed);
        }
    }
}
impl InterruptScope {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn current() -> Option<Self> {
        CURRENT.with(|c| c.borrow().clone())
    }
    pub fn reason(&self) -> Option<String> {
        self.lock().reason.as_ref().map(|v| v.0.clone())
    }
    pub fn cancel(&self, reason: &str) {
        self.cancel_with(reason, Some(TOOL_REASON_HOST_CANCELLED));
    }
    pub fn cancel_with(&self, reason: &str, tool_reason: Option<&str>) {
        let targets = {
            let mut state = self.lock();
            state.reason = Some((reason.into(), tool_reason.map(str::to_owned)));
            state.agents.clone()
        };
        for (_, agent) in targets {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                request_hard_interrupt(agent.as_ref(), Some(reason), tool_reason)
            }));
        }
    }
    pub fn track(&self, agent: Target) -> Registration {
        let token = Registration {
            key: Arc::new(()),
            scope: self.clone(),
        };
        let reason = {
            let mut state = self.lock();
            state.agents.push((token.key.clone(), agent.clone()));
            state.reason.clone()
        };
        if let Some((msg, tool)) = reason {
            request_hard_interrupt(agent.as_ref(), Some(&msg), tool.as_deref());
        }
        token
    }
}
pub fn bind_interrupt_scope<T>(scope: Option<InterruptScope>, run: impl FnOnce() -> T) -> T {
    struct Restore(Option<InterruptScope>);
    impl Drop for Restore {
        fn drop(&mut self) {
            CURRENT.with(|c| c.replace(self.0.take()));
        }
    }
    let _restore = Restore(CURRENT.with(|c| c.replace(scope)));
    run()
}
pub fn track_in_interrupt_scope(agent: Target) -> Option<Registration> {
    InterruptScope::current().map(|s| s.track(agent))
}
