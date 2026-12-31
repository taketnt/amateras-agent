//! Resolve the board scope before exposing operations to a model.
use super::kanban_toolset_context::Selection;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Hidden,
    Worker,
    Board,
}
impl Access {
    pub fn resolve(
        delegated: bool,
        dispatcher_worker: bool,
        requested: Selection,
        profile_enabled: bool,
        discovery_enabled: bool,
    ) -> Self {
        if delegated {
            return Self::Hidden;
        }
        if dispatcher_worker {
            return Self::Worker;
        }
        if profile_enabled
            || requested
                .kanban_toolset_requested()
                .unwrap_or(discovery_enabled)
        {
            Self::Board
        } else {
            Self::Hidden
        }
    }
    pub fn permits(self, name: &str) -> bool {
        match self {
            Self::Hidden => false,
            Self::Worker => !matches!(name, "kanban_list" | "kanban_unblock"),
            Self::Board => true,
        }
    }
    pub fn check_run(self, name: &str, bound_run: Option<u64>) -> Result<(), &'static str> {
        if !self.permits(name) {
            return Err("board operation unavailable");
        }
        if self == Self::Worker
            && matches!(
                name,
                "kanban_complete"
                    | "kanban_block"
                    | "kanban_schedule"
                    | "kanban_request_review"
                    | "kanban_request_changes"
            )
            && bound_run.is_none_or(|id| id == 0)
        {
            return Err("worker has no bound run");
        }
        Ok(())
    }
}

/// Dispatcher identity travels with the selected definitions. The storage
/// handler remains responsible for comparing the live run ID at commit time.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TaskScope {
    pub task: String,
    pub run_id: Option<u64>,
    pub owned: bool,
}
impl TaskScope {
    pub fn from_context(
        context: &crate::agent::delegation_context::DelegationContext,
        env: &crate::agent::delegation_context::Environment,
    ) -> Self {
        let owned = !context.owned_kanban_task(env).is_empty();
        Self {
            task: env
                .get("AMATERAS_KANBAN_TASK")
                .map(|v| v.trim().to_owned())
                .unwrap_or_default(),
            run_id: if owned {
                env.get("AMATERAS_KANBAN_RUN_ID")
                    .and_then(|v| v.trim().parse().ok())
                    .filter(|id| *id > 0)
            } else {
                None
            },
            owned,
        }
    }
    pub fn resolve_target(
        &self,
        name: &str,
        args: &mut serde_json::Value,
    ) -> Result<(), &'static str> {
        if !matches!(
            name,
            "kanban_complete"
                | "kanban_block"
                | "kanban_schedule"
                | "kanban_request_review"
                | "kanban_request_changes"
                | "kanban_heartbeat"
                | "kanban_attach"
                | "kanban_attach_url"
                | "kanban_unblock"
                | "kanban_comment"
        ) {
            return Ok(());
        }
        let explicit = match &args["task_id"] {
            serde_json::Value::Null => "",
            serde_json::Value::String(s) => s.trim(),
            _ => return Err("invalid task id"),
        };
        let own = self.task.trim();
        if !self.owned {
            if !own.is_empty() && explicit == own {
                return Err("inherited task is read-only");
            }
            return Ok(());
        }
        Access::Worker.check_run(name, self.run_id)?;
        if name == "kanban_comment" && !explicit.is_empty() {
            return Ok(());
        }
        if own.is_empty() || (!explicit.is_empty() && explicit != own) {
            return Err("worker task mismatch");
        }
        args["task_id"] = own.into();
        Ok(())
    }
}

crate::hermes_cli::config::readers! {
    Config {
        toolsets,
        platform_toolsets,
    }
    LoadConfig {
        kanban_auto_subscribe_on_create ["kanban", "auto_subscribe_on_create"] => true,
    }
}

pub fn matches_goal_mode_block_allowed_kinds(value: &str) -> bool {
    matches!(value, "dependency" | "needs_input")
}
