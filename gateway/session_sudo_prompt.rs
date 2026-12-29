//! Ask only the host's local privilege UI. This module cannot obtain a password,
//! run a command or elevate the gateway.
use super::session_secret_prompt::{LocalPrompt, LocalPromptHost, Operation, Outcome};
pub const SUDO_TIMEOUT_S: u64 = 120;
pub fn ask_sudo(ctx: &LocalPrompt<'_>, host: &mut impl LocalPromptHost) -> Outcome {
    if !ctx.connection.allows("session:control") {
        return Outcome::Unavailable;
    }
    ctx.run(host, Operation::Sudo, SUDO_TIMEOUT_S)
}
pub fn sudo_prompt_scope(ctx: &LocalPrompt<'_>, host: &mut impl LocalPromptHost) -> Outcome {
    ask_sudo(ctx, host)
}
