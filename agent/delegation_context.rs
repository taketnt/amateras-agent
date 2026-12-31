//! Explicit execution context for nested work. No process-global session state.
use std::{collections::BTreeMap, path::Path};
pub type Environment = BTreeMap<String, String>;
pub const CHILD_MARKER: &str = "AMATERAS_DELEGATED_CHILD_CONTEXT";
const TASK: &str = "AMATERAS_KANBAN_TASK";
const OWNER_KEYS: [&str; 5] = [
    TASK,
    "AMATERAS_KANBAN_RUN_ID",
    "AMATERAS_KANBAN_CLAIM_LOCK",
    "AMATERAS_KANBAN_GOAL_MODE",
    "AMATERAS_KANBAN_GOAL_MAX_TURNS",
];
#[derive(Clone, Default)]
pub struct DelegationContext {
    child: bool,
    non_dispatcher: bool,
    pub session_id: String,
    pub delegation_id: String,
}
fn present(env: &Environment, key: &str) -> bool {
    env.get(key).is_some_and(|v| !v.is_empty())
}
impl DelegationContext {
    pub fn delegated_child_context(&self, session: &str, id: Option<&str>) -> Self {
        Self {
            child: true,
            non_dispatcher: true,
            session_id: session.into(),
            delegation_id: id.filter(|id| !id.is_empty()).unwrap_or(session).into(),
        }
    }
    pub fn non_dispatcher_owned_context(&self) -> Self {
        Self {
            non_dispatcher: true,
            ..self.clone()
        }
    }
    pub fn is_delegated_child_process_context(&self, env: &Environment) -> bool {
        self.child || present(env, CHILD_MARKER)
    }
    pub fn is_dispatcher_owned_worker_context(&self, env: &Environment) -> bool {
        !self.non_dispatcher && !self.is_delegated_child_process_context(env)
    }
    pub fn explicit_board_intent_is_pinned(&self, env: &Environment) -> bool {
        self.is_delegated_child_process_context(env)
            || env.get(TASK).is_some_and(|v| !v.trim().is_empty())
    }
    pub fn owned_kanban_task<'a>(&self, env: &'a Environment) -> &'a str {
        if self.is_dispatcher_owned_worker_context(env) {
            env.get(TASK).map_or("", |s| s.trim())
        } else {
            ""
        }
    }
    pub fn kanban_path_is_fenced(&self, env: &Environment, path: &Path) -> bool {
        if self.child {
            return true;
        }
        let Some(root) = env.get(CHILD_MARKER).filter(|s| !s.is_empty()) else {
            return false;
        };
        if root == "1" {
            return true;
        }
        let (Ok(file), Ok(base)) = (path.canonicalize(), Path::new(root).canonicalize()) else {
            return true;
        };
        file.starts_with(base)
            || env
                .get("AMATERAS_KANBAN_DB")
                .filter(|s| !s.trim().is_empty())
                .is_some_and(|v| Path::new(v).canonicalize().map_or(true, |p| p == file))
    }
    /// Input is an already filtered child environment, never the host environment.
    pub fn delegated_child_subprocess_env(
        &self,
        env: &Environment,
        root: Option<&Path>,
    ) -> Environment {
        let mut result = env.clone();
        if self.is_delegated_child_process_context(env) || present(env, TASK) {
            for key in OWNER_KEYS {
                result.remove(key);
            }
            if result
                .get("AMATERAS_SESSION_SOURCE")
                .is_some_and(|v| v == "kanban")
            {
                result.remove("AMATERAS_SESSION_SOURCE");
            }
            let marker = env
                .get(CHILD_MARKER)
                .filter(|s| !s.is_empty())
                .map(String::as_str)
                .or_else(|| root.filter(|p| p.is_absolute()).and_then(Path::to_str))
                .unwrap_or("1");
            result.insert(CHILD_MARKER.into(), marker.into());
        }
        result
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("AMATERAS_KANBAN_DB", InputType::Text, None),
        Input::new("AMATERAS_KANBAN_TASK", InputType::Text, None),
    ]
};
