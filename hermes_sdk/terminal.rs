//! SDK terminal contracts over the existing approval-gated backend.
pub use crate::terminal_backends::{
    environment::{BaseEnvironment as TerminalEnvironment, CommandResult},
    path_utils::sanitize_task_id_for_path,
    streams::{ExecutionHost, Request, Scope, TerminalResult},
};
pub const SCRATCH_DIR_MARKER_ENV: &str = "AMATERAS_SCRATCH_DIR";
pub const SCRATCH_TMP_ENV_VARS: [&str; 3] = ["TMPDIR", "TMP", "TEMP"];
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnvironmentConnectionError {
    pub reason: String,
    pub retry_hint: String,
}
pub trait TerminalEnvironmentProvider {
    fn name(&self) -> &str;
    fn environment(&self, task_id: &str)
        -> Result<TerminalEnvironment, EnvironmentConnectionError>;
}
pub fn transform_output(
    result: &mut CommandResult,
    transform: impl FnOnce(&str) -> Option<String>,
) {
    if let Some(output) = transform(&result.output) {
        result.output = output;
    }
}
