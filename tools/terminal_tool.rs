//! Explicit per-session terminal tool. The host supplies an already-bound environment
//! and its launch gate. There is no default shell, discovery or fallback.
use super::{
    registry::{Owner, ToolEntry, ToolRegistry},
    terminal_tool_guards::{deadline_floor, Plan},
    terminal_tool_result::{failure, foreground},
};
use crate::{
    approval::context::{ApprovalContext, ScopedGate},
    terminal_backends::{
        backends::Environment,
        streams::{ServiceStatus, TerminalResult},
    },
};
use serde_json::{json, Value};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

pub fn terminal_schema(streams: bool) -> Value {
    let mut schema = json!({
        "description":"Execute one command in the configured terminal. Use workdir for a single invocation.",
        "parameters":{"type":"object","additionalProperties":false,"required":["command"],
            "properties":{"command":{"type":"string","minLength":1},
            "timeout":{"type":"integer","minimum":1},
            "workdir":{"type":"string","description":"Absolute working directory for this invocation"}}}
    });
    if streams {
        schema["parameters"]["properties"]["background"] = json!({"type":"boolean","default":false,"description":"Return a session process identifier after launch"})
    }
    schema
}

struct State {
    environment: Environment,
    gate: ScopedGate,
    sequence: u64,
}
#[derive(Clone)]
pub struct TerminalTool {
    state: Arc<Mutex<State>>,
    key: String,
    id: String,
    generation: u64,
    streams: bool,
    limit: Duration,
}
impl TerminalTool {
    pub fn new(environment: Environment, gate: ScopedGate) -> TerminalResult<Self> {
        let scope = environment.scope();
        if !gate.matches_session(&scope.session_key) {
            return Err("terminal gate belongs to another session");
        }
        Ok(Self {
            key: scope.session_key.clone(),
            id: scope.session_id.clone(),
            generation: scope.generation,
            streams: environment.supports_streams(),
            limit: environment.timeout(),
            state: Arc::new(Mutex::new(State {
                environment,
                gate,
                sequence: 0,
            })),
        })
    }
    fn state(&self, ctx: &ApprovalContext) -> TerminalResult<std::sync::MutexGuard<'_, State>> {
        if ctx.session_key != self.key || ctx.session_id != self.id {
            return Err("foreign terminal session");
        }
        self.state
            .try_lock()
            .map_err(|_| "terminal busy or unavailable")
    }
    fn invoke(&self, ctx: &ApprovalContext, args: &Value) -> TerminalResult<Value> {
        let plan = Plan::parse(args, self.limit, self.streams)?;
        let mut lease = self.state(ctx)?;
        let State {
            environment,
            gate,
            sequence,
        } = &mut *lease;
        if plan.background {
            *sequence = sequence
                .checked_add(1)
                .ok_or("process sequence exhausted")?;
            let name = format!("session-{}-{}", self.generation, sequence);
            environment.start_command(
                ctx,
                gate,
                &name,
                plan.command.into(),
                plan.cwd,
                plan.timeout,
            )?;
            return Ok(json!({"status":"running","process_id":name,"error":null}));
        }
        let result =
            environment.execute(ctx, gate, plan.command, plan.cwd, Some(plan.timeout), None)?;
        Ok(foreground(plan.command, result))
    }
    pub(crate) fn session_key(&self) -> &str {
        &self.key
    }
    pub fn supports_background(&self) -> bool {
        self.streams
    }
    pub fn register(&self, registry: &mut ToolRegistry) -> TerminalResult<()> {
        let tool = self.clone();
        let mut entry = ToolEntry::new(
            "terminal",
            "terminal",
            terminal_schema(self.streams),
            Owner::Builtin,
            |_| failure("missing terminal context").to_string(),
        )
        .with_context_handler(move |ctx, args| {
            tool.invoke(ctx, args).unwrap_or_else(failure).to_string()
        });
        let limit = self.limit;
        entry.deadline_floor = Some(Arc::new(move |args| {
            deadline_floor(args, limit).unwrap_or_default()
        }));
        entry.search_hint = "Run a command in the configured terminal".into();
        registry.register(Some(&self.key), entry, false)
    }
    pub fn poll(
        &self,
        ctx: &ApprovalContext,
        process_id: &str,
        wait: Duration,
    ) -> TerminalResult<ServiceStatus> {
        self.state(ctx)?
            .environment
            .poll_service(ctx, process_id, wait)
    }
    pub fn stop(
        &self,
        ctx: &ApprovalContext,
        process_id: &str,
        force: bool,
    ) -> TerminalResult<bool> {
        self.state(ctx)?
            .environment
            .stop_service(ctx, process_id, force)
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("TERMINAL_CONTAINER_PERSISTENT", InputType::Flag, None),
        Input::new(
            "TERMINAL_DOCKER_MOUNT_CWD_TO_WORKSPACE",
            InputType::Flag,
            None,
        ),
        Input::new("TERMINAL_DOCKER_NETWORK", InputType::Flag, None),
        Input::new("TERMINAL_DOCKER_ORPHAN_REAPER", InputType::Flag, None),
        Input::new(
            "TERMINAL_DOCKER_PERSIST_ACROSS_PROCESSES",
            InputType::Flag,
            None,
        ),
        Input::new("TERMINAL_DOCKER_RUN_AS_HOST_USER", InputType::Flag, None),
        Input::new("TERMINAL_DOCKER_SNAP_COMPAT", InputType::Flag, None),
        Input::new("TERMINAL_LOCAL_PERSISTENT", InputType::Flag, None),
        Input::new("TERMINAL_SSH_PASSTHROUGH_ENV", InputType::Flag, None),
        Input::new("TERMINAL_SSH_SYNC_FILES", InputType::Flag, None),
    ]
};

crate::hermes_cli::config::readers! {
    Config {
        env_type,
        docker_mount_cwd_to_workspace,
        docker_volumes => [],
        host_cwd,
    }
    ContainerConfig {
        docker_orphan_reaper => true,
        docker_shared_container_key => "",
    }
    RawConfig {
        terminal,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct SessionScope {
        env_type: String,
        persistent: bool,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct ApprovalVerdict {
        note: Option<String> => null,
        approved_run: bool => false,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct ExecPlan {
        config: std::collections::BTreeMap<String, serde_json::Value>,
        env_type: String,
        effective_task_id: String,
        image: String,
        cwd: String,
        host_cwd: Option<String>,
        effective_timeout: i64,
        backends: std::collections::BTreeSet<String>,
        promoted_from_foreground_timeout: Option<i64> => null,
        auto_background_command: Option<String> => null,
    }
}

pub fn lookup_image_key_by_backend(key: &str) -> Option<&'static str> {
    match key {
        "docker" => Some("docker_image"),
        "modal" => Some("modal_image"),
        "daytona" => Some("daytona_image"),
        _ => None,
    }
}

crate::native::inputs::fields! {
    Args {
        command,
        heartbeat || 0,
        notify,
        notify_on_complete => false,
        persist_on_release => false,
        pty => false,
        timeout,
        watch_patterns,
        workdir,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        error,
        notify_on_complete,
    }
    Result {
        cwd_fallback,
        pid,
        yielded_session_id,
    }
}

pub const PRE_EXEC_GUARD_MIN_TIMEOUT_S: usize = 30;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Overrides {
        cwd,
        cwd_source,
        env_type,
    }
}

crate::native::inputs::required! {
    Approval {
        approved,
        pre_approved,
        user_summary,
    }
    Config {
        cwd,
        env_type,
        host_cwd,
        timeout,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Args {
        code ["code"],
        command ["command"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Approval {
        allow_permanent => true,
        pattern_key => "",
        pre_approved,
        smart_approved,
        smart_denied => false,
        status,
        user_approved,
        user_summary,
    }
    Config {
        docker_mount_cwd_to_workspace,
        docker_volumes => [],
        env_type,
        host_cwd,
    }
    ContainerConfig {
        docker_orphan_reaper => true,
        docker_shared_container_key => "",
    }
    Kw {
        session_id,
        task_id,
    }
    Overrides {
        workspace_key,
    }
    RawConfig {
        terminal,
    }
}

crate::native::inputs::assign! {
    Body {
        set_status ["status"],
        set_traceback ["traceback"],
    }
    Data {
        set_promoted_from_foreground ["promoted_from_foreground"],
    }
}

crate::native::inputs::checks! {
    Approval {
        has_pre_approved ["pre_approved"] truthy,
        has_smart_approved ["smart_approved"] truthy,
        has_user_approved ["user_approved"] truthy,
        status_is_pending_approval ["status"] eq => "pending_approval",
    }
    Args {
        has_background ["background"] truthy,
    }
    Config {
        env_type_is_not_docker ["env_type"] ne => "docker",
        has_docker_mount_cwd_to_workspace ["docker_mount_cwd_to_workspace"] truthy,
    }
    Overrides {
        cwd_source_is_not_session ["cwd_source"] ne => "session",
        cwd_source_is_process ["cwd_source"] eq => "process",
    }
    Result {
        has_yielded_session_id ["yielded_session_id"] truthy,
    }
}
