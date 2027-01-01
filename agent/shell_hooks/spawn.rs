//! No shell, environment inheritance, executable discovery or implicit process launch.
use super::{
    registry::{Features, Registration},
    wire::{Payload, MAX_OUTPUT},
};
use crate::approval::detection::shell_tokens::shell_tokens_with_spans;
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Instant,
};
#[derive(Clone, Default)]
pub struct Cancellation(Arc<AtomicBool>);
impl Cancellation {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }
    pub fn cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}
pub struct HookRequest<'a> {
    pub argv: &'a [String],
    pub script: &'a [u8],
    pub stdin_json: &'a str,
    pub cwd: &'a str,
    pub deadline: Instant,
    pub output_limit: usize,
    pub(super) registration: &'a Registration,
    pub(super) cancel: &'a Cancellation,
}
impl HookRequest<'_> {
    pub fn stopped(&self) -> bool {
        self.registration.cancelled() || self.cancel.cancelled() || Instant::now() >= self.deadline
    }
}
pub struct HookResult {
    pub returncode: i32,
    pub stdout: String,
    pub stderr: String,
}
impl HookResult {
    pub(super) fn bounded(&self) -> bool {
        self.stdout.len() <= MAX_OUTPUT && self.stderr.len() <= MAX_OUTPUT
    }
}
/// Implementations must bind argv to the exact pinned bytes, isolate environment and credentials,
/// bound both streams while draining, and stop the whole process group when stopped() becomes true.
pub trait HookHost {
    fn features(&self) -> Features;
    fn fullmatch(&self, pattern: &str, tool: &str) -> Option<bool>;
    fn approve_public_input(&self, argv: &[String], payload: &Payload<'_>, stdin: &str) -> bool;
    fn run_approved(&mut self, request: &HookRequest<'_>) -> Result<HookResult, &'static str>;
    fn approve_public_output(&self, output: &HookResult) -> bool;
}
pub fn split_command_line(command: &str) -> Result<Vec<String>, &'static str> {
    if command.len() > 16384
        || command.contains([';', '|', '&', '<', '>', '$', '\x60'])
        || command.chars().any(char::is_control)
    {
        return Err("unsupported hook command");
    }
    let tokens = shell_tokens_with_spans(command, 0).map_err(|_| "unverifiable hook command")?;
    if tokens.is_empty() || tokens.len() > 256 || tokens[0].value.is_empty() {
        return Err("invalid hook arguments");
    }
    let mut end = 0;
    for token in &tokens {
        if !command[end..token.start].trim().is_empty() || token.value.chars().any(char::is_control)
        {
            return Err("invalid argument boundary");
        }
        end = token.end;
    }
    if !command[end..].trim().is_empty() {
        return Err("unparsed hook suffix");
    }
    Ok(tokens.into_iter().map(|v| v.value).collect())
}

crate::native::inputs::assign! {
    Result {
        set_error ["error"],
    }
}
