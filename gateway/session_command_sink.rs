//! Local command handlers write their intent here. Only the client submits the next turn.
#[derive(Default)]
pub struct CommandSink {
    pub notices: Vec<String>,
    pub prompt: Option<String>,
    pub goal_resume: Option<String>,
    pub display: Option<String>,
    pub attachments_used: bool,
}
/// Explicit scope keeps nested handlers and concurrent sessions isolated.
pub fn capture<T>(handler: impl FnOnce(&mut CommandSink) -> T) -> (T, CommandSink) {
    let mut sink = CommandSink::default();
    let result = handler(&mut sink);
    (result, sink)
}
