//! Explicit terminal host boundary. No subprocess, socket, listener or environment inheritance here.
use super::{
    environment_session_env::{valid_cwd, SessionEnv},
    environment_wait::WaitEvent,
};
use crate::approval::context::{ApprovalContext, ScopedGate};
use serde_json::{json, Value};
use std::{sync::Arc, time::Duration};
pub type TerminalResult<T> = Result<T, &'static str>;
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Scope {
    pub session_key: String,
    pub session_id: String,
    pub generation: u64,
}
impl Scope {
    pub fn matches(&self, ctx: &ApprovalContext) -> bool {
        !self.session_id.trim().is_empty()
            && !self.session_key.trim().is_empty()
            && self.session_id == ctx.session_id
            && self.session_key == ctx.session_key
    }
}
pub struct Request {
    pub command: String,
    pub cwd: String,
    pub timeout: Duration,
    pub environment: SessionEnv,
    pub stdin: Option<String>,
}
pub struct ApprovedLaunch<'a> {
    scope: &'a Scope,
    request: &'a Request,
    name: Option<&'a str>,
}
impl ApprovedLaunch<'_> {
    pub fn scope(&self) -> &Scope {
        self.scope
    }
    pub fn request(&self) -> &Request {
        self.request
    }
    pub fn service_name(&self) -> Option<&str> {
        self.name
    }
}
pub struct Poll {
    /// Redact before splitting into chunks. Never return a partial credential.
    pub scrubbed_output: String,
    /// Set only once all output and the final stream-scrubber tail have been drained.
    pub exit_code: Option<i32>,
    /// Control data must originate from a separate, trusted channel.
    pub cwd: Option<String>,
    pub pipeline_status: Option<Vec<i32>>,
}
pub trait ProcessHandle: Send + Sync {
    fn scope(&self) -> &Scope;
    fn poll(&self, max_wait: Duration) -> TerminalResult<Poll>;
    fn is_running(&self) -> bool;
    /// Terminate only the original process tree; repeated calls must be idempotent.
    fn terminate(&self, force: bool);
    fn send(&self, _data: &str) -> TerminalResult<()> {
        Err("stream input unavailable")
    }
}
pub trait ExecutionHost: Send + Sync {
    fn current(&self, scope: &Scope) -> bool;
    /// Atomically recheck the scope when launching. Start with an empty environment and
    /// apply only the approved settings. No shell profile or inherited credentials.
    fn spawn(&self, launch: ApprovedLaunch<'_>) -> TerminalResult<Arc<dyn ProcessHandle>>;
    fn interrupted(&self, _scope: &Scope) -> bool {
        false
    }
    fn trace(&self, _event: WaitEvent) {}
    fn activity(&self, _elapsed: Duration) {}
}
pub(crate) fn authorize(
    host: &dyn ExecutionHost,
    scope: &Scope,
    ctx: &ApprovalContext,
    gate: Option<&mut ScopedGate>,
    tool: &str,
    args: &Value,
) -> TerminalResult<()> {
    if !scope.matches(ctx) || !host.current(scope) {
        return Err("stale terminal scope");
    }
    gate.ok_or("approval unavailable")?
        .authorize(ctx, tool, args)?;
    if !host.current(scope) || host.interrupted(scope) {
        return Err("terminal generation changed or interrupted during approval");
    }
    Ok(())
}
pub(crate) fn open_stream(
    host: &dyn ExecutionHost,
    scope: &Scope,
    ctx: &ApprovalContext,
    gate: Option<&mut ScopedGate>,
    request: &Request,
    name: Option<&str>,
) -> TerminalResult<Arc<dyn ProcessHandle>> {
    if !valid_cwd(&request.cwd)
        || request.command.trim().is_empty()
        || request.command.contains('\0')
        || request.timeout.is_zero()
        || name.is_some_and(|s| s.trim().is_empty() || s.chars().any(char::is_control))
    {
        return Err("invalid terminal launch");
    }
    let args = json!({"command":request.command,"cwd":request.cwd,"timeout_ms":request.timeout.as_millis().min(u64::MAX as u128) as u64,
        "stdin":request.stdin,"environment":request.environment.values(),"process_name":name,"generation":scope.generation});
    authorize(host, scope, ctx, gate, "terminal", &args)?;
    let child = host.spawn(ApprovedLaunch {
        scope,
        request,
        name,
    })?;
    if child.scope() != scope || !host.current(scope) {
        child.terminate(true);
        return Err("terminal generation changed during launch");
    }
    Ok(child)
}
pub fn stale_browser_path(request: &[u8], reply: &[u8]) -> bool {
    request.starts_with(b"GET /devtools/browser/")
        && (reply.starts_with(b"HTTP/1.1 404 ") || reply.starts_with(b"HTTP/1.0 404 "))
}
pub fn quote_argument(s: &str) -> String {
    if !s.is_empty()
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_@%+=:,./-".contains(&c))
    {
        s.to_owned()
    } else {
        format!("'{}'", s.replace('\'', "'\"'\"'"))
    }
}
pub fn command_from_argv(argv: &[String]) -> TerminalResult<String> {
    if argv
        .first()
        .is_none_or(|s| s.trim().is_empty() || s.starts_with('-'))
        || argv.iter().any(|s| s.contains('\0'))
    {
        return Err("invalid command arguments");
    }
    Ok(argv
        .iter()
        .map(|s| quote_argument(s))
        .collect::<Vec<_>>()
        .join(" "))
}

/// Session-owned service. The handle is never exposed to a different session,
/// even if the next process has the same human-readable name.
pub(crate) struct Service {
    child: Arc<dyn ProcessHandle>,
    started: std::time::Instant,
    timeout: Duration,
    output: super::environment_output::BoundedOutputCollector,
    code: Option<i32>,
    timed_out: bool,
}
pub struct ServiceStatus {
    pub running: bool,
    pub returncode: Option<i32>,
    pub timed_out: bool,
    pub output: String,
    pub total_chars: usize,
    pub cut: Option<super::environment_output::OutputCut>,
}
impl Service {
    pub(crate) fn new(
        child: Arc<dyn ProcessHandle>,
        timeout: Duration,
        output_limit: usize,
    ) -> Self {
        Self {
            child,
            started: std::time::Instant::now(),
            timeout,
            output: super::environment_output::BoundedOutputCollector::new(output_limit),
            code: None,
            timed_out: false,
        }
    }
    pub(crate) fn running(&self) -> bool {
        self.child.is_running()
    }
    pub(crate) fn stop(&mut self, force: bool) {
        if self.running() {
            self.child.terminate(force)
        }
    }
    pub(crate) fn expire(&mut self) {
        if self.code.is_none() && self.started.elapsed() >= self.timeout && self.child.is_running()
        {
            self.stop(true);
            self.timed_out = true;
            self.code = Some(124)
        }
    }
    pub(crate) fn poll(
        &mut self,
        host: &dyn ExecutionHost,
        scope: &Scope,
        wait: Duration,
    ) -> TerminalResult<ServiceStatus> {
        if self.child.scope() != scope || !host.current(scope) {
            return Err("foreign terminal service");
        }
        if host.interrupted(scope) {
            self.stop(true);
            return Err("service interrupted");
        }
        self.expire();
        if self.code.is_none() {
            let remaining = self.timeout.saturating_sub(self.started.elapsed());
            let p = self.child.poll(wait.min(remaining))?;
            if !host.current(scope) || self.child.scope() != scope || host.interrupted(scope) {
                self.stop(true);
                return Err("terminal service generation changed");
            }
            self.output.append(&p.scrubbed_output);
            self.code = p.exit_code;
            self.expire();
        }
        let (output, cut) = self.output.render("");
        Ok(ServiceStatus {
            running: self.running(),
            returncode: self.code,
            timed_out: self.timed_out,
            output,
            total_chars: self.output.total_chars(),
            cut,
        })
    }
}
impl Drop for Service {
    fn drop(&mut self) {
        self.stop(true)
    }
}
