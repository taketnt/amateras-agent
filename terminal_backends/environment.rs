//! Foreground execution over an explicitly authorized, generation-bound host.
use super::{
    environment_foreground::Foreground,
    environment_output::{BoundedOutputCollector, OutputCut},
    environment_session_env::{valid_cwd, SessionEnv},
    environment_wait::{Event, WaitTrace},
    streams::{self, ExecutionHost, Request, Scope, TerminalResult},
};
use crate::approval::context::{ApprovalContext, ScopedGate};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

pub fn get_sandbox_dir(home: &Path, custom: Option<&Path>) -> PathBuf {
    custom
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| home.join("sandboxes"))
}
pub struct CommandResult {
    pub output: String,
    pub returncode: i32,
    pub interrupted: bool,
    pub timed_out: bool,
    pub cwd: Option<String>,
    pub pipeline_status: Option<Vec<i32>>,
    pub cut: Option<OutputCut>,
    pub output_total_chars: usize,
}
pub struct BaseEnvironment {
    scope: Scope,
    host: Arc<dyn ExecutionHost>,
    foreground: Arc<Foreground>,
    cwd: String,
    settings: SessionEnv,
    timeout: Duration,
    output_limit: usize,
}
impl BaseEnvironment {
    pub fn new(
        scope: Scope,
        host: Arc<dyn ExecutionHost>,
        foreground: Arc<Foreground>,
        cwd: &str,
        settings: SessionEnv,
        timeout: Duration,
        output_limit: usize,
    ) -> TerminalResult<Self> {
        if !valid_cwd(cwd)
            || scope.session_key.trim().is_empty()
            || scope.session_id.trim().is_empty()
            || !host.current(&scope)
        {
            return Err("invalid terminal session");
        }
        if timeout.is_zero() || output_limit == 0 {
            return Err("terminal limits required");
        }
        Ok(Self {
            scope,
            host,
            foreground,
            cwd: cwd.into(),
            settings,
            timeout,
            output_limit,
        })
    }
    pub fn cwd(&self) -> &str {
        &self.cwd
    }
    pub fn execute(
        &mut self,
        ctx: &ApprovalContext,
        gate: Option<&mut ScopedGate>,
        command: &str,
        cwd: Option<&str>,
        timeout: Option<Duration>,
        stdin: Option<String>,
    ) -> TerminalResult<CommandResult> {
        if self.host.interrupted(&self.scope) {
            return Err("interrupted before launch");
        }
        let dir = cwd.filter(|s| !s.is_empty()).unwrap_or(&self.cwd);
        let move_session = dir == self.cwd.as_str();
        let request = Request {
            command: command.into(),
            cwd: dir.into(),
            timeout: timeout.unwrap_or(self.timeout),
            environment: self.settings.clone(),
            stdin,
        };
        let launch = self.foreground.enter()?;
        let child =
            streams::open_stream(self.host.as_ref(), &self.scope, ctx, gate, &request, None)?;
        let mut guard = launch.register(child.clone())?;
        let mut output = BoundedOutputCollector::new(self.output_limit);
        let mut wait = WaitTrace::new(request.timeout);
        self.host.trace(wait.event(Event::Enter));
        let (mut observed, mut pipeline) = (None, None);
        let (returncode, interrupted, timed_out, suffix) = loop {
            if !self.host.current(&self.scope) || guard.cancelled() {
                return Err("terminal session no longer current");
            }
            if self.host.interrupted(&self.scope) {
                self.host.trace(wait.event(Event::Interrupted));
                child.terminate(false);
                break (130, true, false, "\n[Command interrupted]".to_owned());
            }
            if wait.remaining().is_zero() {
                self.host.trace(wait.event(Event::Timeout));
                child.terminate(true);
                let newline = if output.total_chars() == 0 { "" } else { "\n" };
                break (
                    124,
                    false,
                    true,
                    format!(
                        "{newline}[Command timed out after {}s]",
                        request.timeout.as_secs_f64()
                    ),
                );
            }
            let poll = match child.poll(wait.next_poll()) {
                Ok(p) => p,
                Err(reason) => {
                    self.host.trace(wait.event(Event::ExceptionExit));
                    return Err(reason);
                }
            };
            output.append(&poll.scrubbed_output);
            if let Some(path) = poll.cwd.filter(|s| valid_cwd(s)) {
                observed = Some(path);
            }
            if poll.pipeline_status.is_some() {
                pipeline = poll.pipeline_status;
            }
            if let Some(code) = poll.exit_code {
                self.host.trace(wait.event(Event::NaturalExit(code)));
                break (code, false, false, String::new());
            }
            wait.touch_activity_if_due(|elapsed| self.host.activity(elapsed));
            if let Some(event) = wait.heartbeat() {
                self.host.trace(event);
            }
        };
        if !self.host.current(&self.scope) || !guard.finish() {
            return Err("terminal generation changed during execution");
        }
        if interrupted || timed_out {
            observed = None;
            pipeline = None;
        }
        if move_session {
            if let Some(path) = &observed {
                self.cwd.clone_from(path);
            }
        }
        let output_total_chars = output.total_chars();
        let (output, cut) = output.render(&suffix);
        Ok(CommandResult {
            output,
            returncode,
            interrupted,
            timed_out,
            cwd: observed,
            pipeline_status: pipeline,
            cut,
            output_total_chars,
        })
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("TERMINAL_SANDBOX_DIR", InputType::Text, None)]
};

crate::native::failure::named! {
    FileFetchError: ["RuntimeError", "Exception"],
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        control_lines => {},
        cwd_observed,
    }
    State {
        interval => 10.0,
    }
}

pub const EXECUTE_WAIT_BOUND_GRACE_S: f64 = 2.0;
pub const FETCH_TIMEOUT_SECONDS: usize = 300;

crate::native::inputs::fields! {
    @module runtime_inputs;
    ProbeResult {
        returncode || 0,
        stdout,
    }
}

crate::native::inputs::required! {
    Result {
        cwd,
        cwd_observed,
        output,
    }
    State {
        last_touch,
        start,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Params {
        cwd_fallback ["cwd_fallback"],
    }
}

crate::native::inputs::assign! {
    Result {
        set_cwd ["cwd"],
        set_cwd_accepted ["cwd_accepted"],
        set_cwd_fallback ["cwd_fallback"],
        set_cwd_observed ["cwd_observed"] => true,
        set_environment_recreated ["environment_recreated"] => true,
        set_output ["output"],
        set_pipeline_status ["pipeline_status"],
        set_stdin_error ["stdin_error"],
    }
    State {
        set_last_touch ["last_touch"],
    }
}
