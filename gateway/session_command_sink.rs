//! Local command handlers write their intent here. Only the client submits the next turn.
#[derive(Default, Debug, PartialEq, Eq)]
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

/// The active sink belongs to one command context. Passing the context explicitly
/// avoids leaking captured notices between tasks running on a shared thread.
#[derive(Default)]
pub struct CommandContext {
    stack: Vec<CommandSink>,
}
impl CommandContext {
    pub fn active_sink(&mut self) -> Option<&mut CommandSink> {
        self.stack.last_mut()
    }
    pub fn capture<T>(&mut self, handler: impl FnOnce(&mut Self) -> T) -> (T, CommandSink) {
        self.stack.push(CommandSink::default());
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| handler(self)));
        let sink = self.stack.pop().unwrap_or_default();
        match result {
            Ok(value) => (value, sink),
            Err(payload) => std::panic::resume_unwind(payload),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nested_commands_have_distinct_delivery_intents() {
        let mut ctx = CommandContext::default();
        assert!(ctx.active_sink().is_none());
        let (_, outer) = ctx.capture(|ctx| {
            ctx.active_sink().unwrap().notices.push("ack".into());
            let (answer, inner) = ctx.capture(|nested| {
                let sink = nested.active_sink().unwrap();
                sink.attachments_used = true;
                sink.display = Some("review".into());
                42
            });
            assert_eq!(answer, 42);
            assert!(inner.attachments_used);
            assert!(inner.notices.is_empty());
            ctx.active_sink().unwrap().goal_resume = Some("task".into());
        });
        assert!(ctx.active_sink().is_none());
        assert_eq!(outer.notices, ["ack"]);
        assert_eq!(outer.goal_resume.as_deref(), Some("task"));
        assert!(!outer.attachments_used);
        assert!(outer.display.is_none());
    }
    #[test]
    fn unwinding_restores_parent_and_handler_errors_are_returned() {
        let mut ctx = CommandContext::default();
        let (_, outer) = ctx.capture(|ctx| {
            ctx.active_sink().unwrap().prompt = Some("continue".into());
            let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                ctx.capture::<()>(|_| panic!("local failure"));
            }));
            assert!(failed.is_err());
            assert_eq!(
                ctx.active_sink().unwrap().prompt.as_deref(),
                Some("continue")
            );
        });
        assert_eq!(outer.prompt.as_deref(), Some("continue"));
        let (err, sink) = capture(|_| Err::<(), _>("error"));
        assert_eq!(err, Err("error"));
        assert_eq!(sink, CommandSink::default());
    }
}
