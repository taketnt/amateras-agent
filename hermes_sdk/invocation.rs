//! Host-supplied invocation identities and scoped capabilities.
use super::{
    ids::*,
    services::{Choice, Services, SessionService},
};
pub struct Invocation<'a> {
    pub services: Option<&'a Services<'a>>,
    pub session: Option<&'a dyn SessionService>,
}
impl<'a> Invocation<'a> {
    pub fn services(&self) -> Result<&'a Services<'a>, &'static str> {
        self.services
            .ok_or("No profile services bound to this invocation")
    }
    pub fn session(&self) -> Result<&'a dyn SessionService, &'static str> {
        self.session.ok_or("No session bound to this invocation")
    }
}
pub struct ToolCall<'a> {
    pub invocation: Invocation<'a>,
    pub session_id: SessionId,
    pub task_id: Option<TaskId>,
    pub conversation_id: Option<ConversationId>,
    pub user_task: Option<String>,
    pub interrupted: &'a dyn Fn() -> bool,
}
impl ToolCall<'_> {
    pub fn interrupted(&self) -> bool {
        (self.interrupted)()
    }
}
pub struct HookContext<'a> {
    pub invocation: Invocation<'a>,
    pub plugin_id: PluginId,
}
pub struct CommandContext<'a> {
    pub invocation: Invocation<'a>,
    pub session_id: SessionId,
    pub session_key: SessionKey,
    pub platform: String,
    pub source: String,
}
impl CommandContext<'_> {
    pub fn ask_choice(
        &self,
        title: &str,
        choices: &[Choice],
    ) -> Result<Option<String>, &'static str> {
        let labels = choices.iter().map(|c| c.label.clone()).collect::<Vec<_>>();
        let question = crate::gateway::plugin_command_choice::Choice {
            question: title,
            labels: &labels,
            id: self.session_key.as_ref(),
        };
        if !question.valid() {
            return Err("invalid choice prompt");
        }
        let answer = self.invocation.session()?.ask(title, choices);
        Ok(answer.filter(|value| choices.iter().any(|choice| choice.value == *value)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn missing_bindings_and_live_interruption() {
        let stopped = std::cell::Cell::new(false);
        let tool = ToolCall {
            invocation: Invocation {
                services: None,
                session: None,
            },
            session_id: "".into(),
            task_id: None,
            conversation_id: None,
            user_task: None,
            interrupted: &|| stopped.get(),
        };
        assert_eq!(
            tool.invocation.services().err(),
            Some("No profile services bound to this invocation")
        );
        assert_eq!(
            tool.invocation.session().err(),
            Some("No session bound to this invocation")
        );
        assert!(!tool.interrupted());
        stopped.set(true);
        assert!(tool.interrupted());
    }
}
