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
        Ok(self.invocation.session()?.ask(title, choices))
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

    struct Picks;
    impl SessionService for Picks {
        fn ask(&self, title: &str, choices: &[Choice]) -> Option<String> {
            (title == "pick").then(|| choices[0].value.clone())
        }
    }

    #[test]
    fn ask_choice_returns_the_session_answer() {
        let command = |session: Option<&'static dyn SessionService>| CommandContext {
            invocation: Invocation {
                services: None,
                session,
            },
            session_id: "s".into(),
            session_key: "k".into(),
            platform: "cli".into(),
            source: "user".into(),
        };
        let choices = [Choice {
            value: "a".into(),
            label: "A".into(),
            description: String::new(),
        }];
        assert_eq!(
            command(Some(&Picks)).ask_choice("pick", &choices),
            Ok(Some("a".into()))
        );
        assert_eq!(
            command(Some(&Picks)).ask_choice("other", &choices),
            Ok(None)
        );
        assert_eq!(
            command(None).ask_choice("pick", &choices),
            Err("No session bound to this invocation")
        );
    }
}
