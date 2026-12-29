//! Rust modules are statically linked. An explicit host can initialize optional
//! local registries on demand. No imports, installation, or transport connection.
use std::sync::OnceLock;
pub const POST_LLM_TURN_MODULES: &[&str] = &[
    "agent.rate_limit_tracker",
    "agent.compaction.context_accounting",
    "agent.transports.video_read",
    "agent.tool_call_batches",
    "agent.tool_attempts",
    "agent.tool_executor",
    "agent.terminal_approval_batch",
    "agent.tool_executor_deadline",
    "agent.turn_finite_completions",
    "agent.completion_notices.awaiting",
    "agent.completion_notices.rendering",
    "agent.verification_stop",
    "agent.verify_hooks",
    "agent.kanban_stop",
    "agent.prompt_suggestion",
    "agent.reply_delivery",
    "gateway.session_finite",
    "terminal_backends.process_registry",
    "tools.process_registry_wait_policy",
];
pub const FIRST_TURN_MODULES: &[&str] = &[
    "agent.agent_init",
    "agent.chat_completion_helpers",
    "gateway.stream_consumer",
    "agent.subagent_lifecycle",
    "agent.title_generator",
    "agent.system_prompt",
    "agent.anthropic_adapter",
    "agent.transports.chat_completions",
    "agent.side_question_lease",
    "agent.reasoning_timeouts",
    "agent.turn_facade_lease",
    "agent.vault_backends.unlock",
    "gateway.session_cli_turn",
    "gateway.session_ingress",
    "gateway.session_managed_worker",
    "gateway.status_phrases",
    "tools.message_agent_tool",
];

#[derive(Default)]
pub struct Preload {
    completion: OnceLock<Vec<&'static str>>,
}
impl Preload {
    pub fn preload_turn_completion_modules(
        &self,
        mut prepare: impl FnMut(&str) -> bool,
    ) -> &[&'static str] {
        self.completion.get_or_init(|| {
            POST_LLM_TURN_MODULES
                .iter()
                .copied()
                .filter(|name| !prepare(name))
                .collect()
        })
    }
    pub fn preload_first_turn_modules(
        &self,
        mut prepare: impl FnMut(&str) -> bool,
    ) -> Vec<&'static str> {
        let mut unavailable: Vec<_> = FIRST_TURN_MODULES
            .iter()
            .copied()
            .filter(|name| !prepare(name))
            .collect();
        unavailable.extend_from_slice(self.preload_turn_completion_modules(prepare));
        unavailable
    }
}
pub fn finish_boot_warmup(mut prepare: impl FnMut(&str) -> bool) -> Vec<&'static str> {
    ["agent.skill_commands", "display.thinking_verbs"]
        .into_iter()
        .filter(|s| !prepare(s))
        .collect()
}
