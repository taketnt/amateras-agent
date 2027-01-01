//! Host-only interactive submissions. Never route model output through this API.
use crate::{
    approval::context::{ApprovalContext, ScopedGate},
    terminal_backends::{
        backends::Environment, environment::CommandResult, streams::TerminalResult,
    },
    tools::terminal_tool_guards::MAX_COMMAND_BYTES,
};
pub fn is_bang_command(text: &str) -> bool {
    text.trim_start().starts_with('!')
}
pub fn parse_bang_command(text: &str) -> Option<&str> {
    text.trim().strip_prefix('!').map(str::trim)
}
pub fn bang_shell_enabled(ctx: &ApprovalContext) -> bool {
    ctx.surface == "cli"
        && matches!(ctx.platform.as_str(), "" | "cli")
        && ctx.interactive
        && !ctx.no_user_can_answer()
        && matches!(ctx.origin.as_str(), "" | "cli" | "user")
}
pub fn run_bang_command(
    text: &str,
    ctx: &ApprovalContext,
    gate: &mut ScopedGate,
    env: &mut Environment,
) -> TerminalResult<Option<CommandResult>> {
    let Some(command) = parse_bang_command(text) else {
        return Ok(None);
    };
    if !bang_shell_enabled(ctx) || env.backend() != "local" {
        return Err("interactive local terminal required");
    }
    if command.is_empty() || command.len() > MAX_COMMAND_BYTES || command.contains('\0') {
        return Err("invalid shell submission");
    }
    env.execute(ctx, gate, command, None, None, None).map(Some)
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new(
        "AMATERAS_SESSION_PLATFORM",
        InputType::Text,
        None,
    )]
};

pub const DEFAULT_TIMEOUT: usize = 120;
