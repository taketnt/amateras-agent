//! A recording sandbox for exercising the real approval path without OS operations.
use super::{
    plugin::{Kind, Opening, Provider, SandboxIdentity},
    streams::{ApprovedLaunch, ExecutionHost, Poll, ProcessHandle, Scope, TerminalResult},
};
use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

pub const STUB_BACKEND: &str = "recording_sandbox";
pub fn hosted_scope_for(tenant: &str, user: &str, agent: &str) -> TerminalResult<SandboxIdentity> {
    SandboxIdentity::new(tenant, user, agent)
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    Launch,
    Service,
    StopIdle,
    Cleanup,
}
#[derive(Clone)]
pub struct Call {
    pub scope: Scope,
    pub principal: SandboxIdentity,
    pub operation: Operation,
}
#[derive(Default)]
struct State {
    owners: BTreeMap<Scope, SandboxIdentity>,
    calls: Vec<Call>,
    live: BTreeMap<Scope, usize>,
}
#[derive(Default)]
pub struct RecordingSandboxProvider {
    state: Arc<Mutex<State>>,
}
impl RecordingSandboxProvider {
    pub fn admit(&self, scope: &Scope, identity: &SandboxIdentity) -> TerminalResult<()> {
        let mut state = self.state.lock().map_err(|_| "recording unavailable")?;
        if state.owners.contains_key(scope) {
            return Err("scope already owned");
        }
        state.owners.insert(scope.clone(), identity.clone());
        Ok(())
    }
    pub fn calls(&self) -> TerminalResult<Vec<Call>> {
        Ok(self
            .state
            .lock()
            .map_err(|_| "recording unavailable")?
            .calls
            .clone())
    }
    pub fn verify(&self) -> TerminalResult<()> {
        let state = self.state.lock().map_err(|_| "recording unavailable")?;
        if state
            .calls
            .iter()
            .any(|c| state.owners.get(&c.scope) != Some(&c.principal))
        {
            return Err("foreign sandbox call");
        }
        Ok(())
    }
    fn record_stop(&self, scope: &Scope, op: Operation) -> TerminalResult<()> {
        let mut s = self.state.lock().map_err(|_| "recording unavailable")?;
        let principal = s.owners.get(scope).cloned().ok_or("foreign sandbox")?;
        if op == Operation::StopIdle && s.live.get(scope).copied().unwrap_or_default() > 0 {
            return Err("active sandbox");
        }
        s.calls.push(Call {
            scope: scope.clone(),
            principal,
            operation: op,
        });
        Ok(())
    }
}
impl Provider for RecordingSandboxProvider {
    fn name(&self) -> &str {
        STUB_BACKEND
    }
    fn kind(&self) -> Kind {
        Kind::Sandbox
    }
    fn capabilities(&self) -> crate::agent::terminal_env_provider::Capabilities {
        let mut caps =
            crate::agent::terminal_env_provider::Capabilities::new(self.name(), self.kind());
        caps.serves_hosted_scopes = true;
        caps.supports_streams = true;
        caps.default_cwd = Some("/workspace".into());
        caps
    }
    fn uses_host_filesystem(&self) -> bool {
        false
    }
    fn available(&self) -> bool {
        true
    }
    fn bind(&self, scope: &Scope, principal: Option<&SandboxIdentity>) -> TerminalResult<Opening> {
        let principal = principal.ok_or("missing principal")?;
        if self
            .state
            .lock()
            .map_err(|_| "recording unavailable")?
            .owners
            .get(scope)
            != Some(principal)
        {
            return Err("foreign sandbox");
        }
        let host = RecordingHost {
            scope: scope.clone(),
            principal: principal.clone(),
            state: self.state.clone(),
        };
        Ok(Opening {
            scope: scope.clone(),
            identity: Some(principal.clone()),
            kind: Kind::Sandbox,
            host: Arc::new(host),
            scratch: "/tmp".into(),
            persistent: true,
        })
    }
    fn has_running_process(&self, scope: &Scope) -> bool {
        self.state
            .lock()
            .map_or(true, |s| s.live.get(scope).copied().unwrap_or_default() > 0)
    }
    fn stop_idle(&self, scope: &Scope) -> TerminalResult<()> {
        self.record_stop(scope, Operation::StopIdle)
    }
    fn cleanup(&self, scope: &Scope, _force: bool) -> TerminalResult<()> {
        self.record_stop(scope, Operation::Cleanup)
    }
}
struct RecordingHost {
    scope: Scope,
    principal: SandboxIdentity,
    state: Arc<Mutex<State>>,
}
impl ExecutionHost for RecordingHost {
    fn current(&self, scope: &Scope) -> bool {
        scope == &self.scope
            && self
                .state
                .lock()
                .is_ok_and(|s| s.owners.get(scope) == Some(&self.principal))
    }
    fn spawn(&self, launch: ApprovedLaunch<'_>) -> TerminalResult<Arc<dyn ProcessHandle>> {
        let mut s = self.state.lock().map_err(|_| "recording unavailable")?;
        if launch.scope() != &self.scope || s.owners.get(&self.scope) != Some(&self.principal) {
            return Err("foreign launch");
        }
        let service = launch.service_name().is_some();
        s.calls.push(Call {
            scope: self.scope.clone(),
            principal: self.principal.clone(),
            operation: if service {
                Operation::Service
            } else {
                Operation::Launch
            },
        });
        *s.live.entry(self.scope.clone()).or_default() += 1;
        Ok(Arc::new(RecordingProcess {
            scope: self.scope.clone(),
            state: self.state.clone(),
            service,
            running: AtomicBool::new(true),
        }))
    }
}
struct RecordingProcess {
    scope: Scope,
    state: Arc<Mutex<State>>,
    service: bool,
    running: AtomicBool,
}
impl ProcessHandle for RecordingProcess {
    fn scope(&self) -> &Scope {
        &self.scope
    }
    fn poll(&self, _max_wait: Duration) -> TerminalResult<Poll> {
        if !self.service {
            self.terminate(false);
        }
        Ok(Poll {
            scrubbed_output: String::new(),
            exit_code: (!self.is_running()).then_some(0),
            cwd: None,
            pipeline_status: None,
        })
    }
    fn is_running(&self) -> bool {
        self.running.load(Ordering::Acquire)
    }
    fn terminate(&self, _force: bool) {
        if self.running.swap(false, Ordering::AcqRel) {
            if let Ok(mut state) = self.state.lock() {
                if let Some(count) = state.live.get_mut(&self.scope) {
                    *count = count.saturating_sub(1);
                }
            }
        }
    }
}
impl Drop for RecordingProcess {
    fn drop(&mut self) {
        self.terminate(true);
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        status,
    }
}

crate::native::inputs::required! {
    Kwargs {
        sandbox,
        scope,
    }
    Started {
        session_id,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Started {
        session_id,
    }
}

crate::native::inputs::checks! {
    Result {
        status_is_not_found ["status"] eq => "not_found",
    }
}
