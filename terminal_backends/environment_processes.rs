//! Long-lived services. A name is usable only within its original session and generation.
use super::streams::{self, ExecutionHost, Poll, ProcessHandle, Request, Scope, TerminalResult};
use crate::approval::context::{ApprovalContext, ScopedGate};
use serde_json::json;
use std::{collections::BTreeMap, sync::Arc, time::Duration};

pub struct Processes {
    scope: Scope,
    host: Arc<dyn ExecutionHost>,
    table: BTreeMap<String, Arc<dyn ProcessHandle>>,
}
impl Processes {
    pub fn new(scope: Scope, host: Arc<dyn ExecutionHost>) -> Self {
        Self {
            scope,
            host,
            table: BTreeMap::new(),
        }
    }
    pub fn start_process(
        &mut self,
        name: &str,
        request: &Request,
        ctx: &ApprovalContext,
        gate: Option<&mut ScopedGate>,
    ) -> TerminalResult<()> {
        if self.table.get(name).is_some_and(|p| p.is_running()) {
            return Err("process already running");
        }
        let child = streams::open_stream(
            self.host.as_ref(),
            &self.scope,
            ctx,
            gate,
            request,
            Some(name),
        )?;
        if let Some(old) = self.table.insert(name.into(), child) {
            old.terminate(false);
        }
        Ok(())
    }
    fn checked(
        &self,
        name: &str,
        ctx: &ApprovalContext,
        gate: Option<&mut ScopedGate>,
        action: &str,
    ) -> TerminalResult<&dyn ProcessHandle> {
        let p = self.table.get(name).ok_or("unknown process")?;
        if p.scope() != &self.scope {
            return Err("process scope mismatch");
        }
        let args = json!({"name":name,"action":action,"generation":self.scope.generation});
        streams::authorize(
            self.host.as_ref(),
            &self.scope,
            ctx,
            gate,
            "process_manage",
            &args,
        )?;
        Ok(p.as_ref())
    }
    pub fn attach_process(
        &self,
        name: &str,
        ctx: &ApprovalContext,
        gate: Option<&mut ScopedGate>,
        timeout: Duration,
    ) -> TerminalResult<Poll> {
        let child = self.checked(name, ctx, gate, "read")?;
        let poll = child.poll(timeout)?;
        if !self.host.current(&self.scope) {
            return Err("stale process output");
        }
        Ok(poll)
    }
    pub fn send(
        &self,
        name: &str,
        ctx: &ApprovalContext,
        gate: Option<&mut ScopedGate>,
        data: &str,
    ) -> TerminalResult<()> {
        let p = self.table.get(name).ok_or("unknown process")?;
        if p.scope() != &self.scope || !p.is_running() {
            return Err("process no longer available");
        }
        let args =
            json!({"name":name,"action":"write","generation":self.scope.generation,"command":data});
        streams::authorize(
            self.host.as_ref(),
            &self.scope,
            ctx,
            gate,
            "process_manage",
            &args,
        )?;
        p.send(data)
    }
    pub fn stop_process(
        &mut self,
        name: &str,
        ctx: &ApprovalContext,
        gate: Option<&mut ScopedGate>,
    ) -> TerminalResult<bool> {
        let running = self.checked(name, ctx, gate, "stop")?.is_running();
        if let Some(p) = self.table.remove(name) {
            p.terminate(false);
        }
        Ok(running)
    }
    pub fn stop_all_processes(&mut self) {
        for p in std::mem::take(&mut self.table).into_values() {
            p.terminate(true);
        }
    }
}
impl Drop for Processes {
    fn drop(&mut self) {
        self.stop_all_processes();
    }
}
