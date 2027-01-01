//! Session-owned prompt tiers. A host supplies already resolved guidance,
//! memory and environment text; no plugin or process is started here.
use super::{
    context_file_sources::render_context_file_lines,
    prompt_builder::{build_context_files_prompt, ContextConfig, ContextFiles},
};
use serde_json::{json, Value};

#[derive(Default)]
pub struct PromptInput {
    pub files: ContextConfig,
    pub identity: String,
    pub guidance: Vec<String>,
    pub system_message: String,
    pub workspace: String,
    pub post_workspace: Vec<String>,
    pub skills: String,
    pub memory: String,
    pub user: String,
    pub external_memory: String,
    pub after_memory: Vec<String>,
    pub profile_line: String,
    pub timestamp: String,
    pub environment: String,
}
fn join<'a>(parts: impl IntoIterator<Item = &'a str>) -> String {
    parts
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

#[derive(Default, Clone)]
pub struct SystemPrompt {
    stable: String,
    context: String,
    volatile: String,
    memory: String,
    user: String,
    files: ContextFiles,
    stored: Option<String>,
    failed_rebuild: bool,
}
impl PromptInput {
    /// Capture the index once. Changes later in the conversation travel
    /// with the next user turn instead of invalidating the cached prefix.
    pub fn set_skill_index(
        &mut self,
        catalog: &super::skill_utils::Catalog,
        options: &super::prompt_builder::IndexOptions,
    ) {
        self.skills = super::prompt_builder::build_skills_system_prompt(catalog, options);
        if self.skills.is_empty() {
            self.skills = super::skills_index_delta::EMPTY_INDEX.into()
        }
    }
}
impl SystemPrompt {
    pub fn build(input: &PromptInput) -> Self {
        let files = build_context_files_prompt(&input.files);
        let identity = files.identity.as_deref().unwrap_or(&input.identity);
        let mut stable = vec![identity];
        stable.extend(input.guidance.iter().map(String::as_str));
        let mut context = vec![input.system_message.as_str(), &files.project];
        let post = input.post_workspace.iter().map(String::as_str);
        if input.workspace.is_empty() {
            stable.extend(post)
        } else {
            context.push(&input.workspace);
            context.extend(post)
        }
        let mut volatile = vec![
            input.skills.as_str(),
            &input.memory,
            &input.user,
            &input.external_memory,
        ];
        volatile.extend(input.after_memory.iter().map(String::as_str));
        volatile.extend([input.profile_line.as_str(), input.timestamp.as_str()]);
        let runtime;
        if !input.environment.is_empty() {
            const HEAD: &str = "# Amateras runtime environment";
            const END: &str = "<!-- End Amateras runtime environment -->";
            let body = input
                .environment
                .replace(HEAD, &format!("> {HEAD}"))
                .replace(END, "[end of example]");
            runtime = format!("{HEAD}\n\n{body}\n\n{END}");
            volatile.push(&runtime);
        }
        Self {
            stable: join(stable),
            context: join(context),
            volatile: join(volatile),
            memory: input.memory.clone(),
            user: input.user.clone(),
            files,
            ..Default::default()
        }
    }
    pub fn files(&self) -> &ContextFiles {
        &self.files
    }
    pub fn drain_truncation_warnings(&mut self) -> Vec<String> {
        self.files.drain_truncation_warnings()
    }
    pub fn stable(&self) -> &str {
        &self.stable
    }
    pub fn context(&self) -> &str {
        &self.context
    }
    pub fn volatile(&self) -> &str {
        &self.volatile
    }
    pub fn render(&self) -> String {
        self.stored
            .clone()
            .unwrap_or_else(|| join([self.stable(), self.context(), self.volatile()]))
    }
    pub fn from_stored(prompt: String) -> Self {
        Self {
            stored: Some(prompt),
            ..Default::default()
        }
    }
    /// An unsuccessful reconstruction is memoized for this stored prompt
    /// only. No guessed boundary may change the persisted bytes.
    pub fn reconstruct_static_prefix(
        &mut self,
        caching: bool,
        rebuild: impl FnOnce() -> Option<String>,
    ) {
        let Some(stored) = self.stored.as_deref() else {
            return;
        };
        if !caching || stored.is_empty() || !self.stable.is_empty() || self.failed_rebuild {
            return;
        }
        if let Some(prefix) = rebuild().filter(|s| !s.is_empty() && stored.starts_with(s)) {
            self.stable = prefix;
        } else {
            self.failed_rebuild = true
        }
    }
    /// Start with a copy so retry-local text and cache markers never leak
    /// into the session or an adjacent request.
    pub fn request_options(&self, base: &Value, ephemeral: &str) -> Value {
        let mut options = Value::Object(base.as_object().cloned().unwrap_or_default());
        let session = self.render();
        options["static_system_prefix"] = json!(self.stable);
        options["active_system_prompt"] = json!(join([session.as_str(), ephemeral]));
        options["session_system_prompt"] = Value::String(session);
        options
    }

    pub(super) fn snapshot(
        &self,
        tools: &[Value],
        messages: u64,
        compressor: &Value,
        anchor: Option<(u64, &str)>,
    ) -> Value {
        use super::context_breakdown::{live_context_breakdown, stored_context_breakdown};
        if let Some(stored) = self.stored.as_deref() {
            return stored_context_breakdown(stored, tools, messages);
        }
        let agent = json!({"parts":{"stable":self.stable,"context":self.context,"volatile":self.volatile,
            "memory":self.memory,"user":self.user},"tools":tools,"context_compressor":compressor});
        let mut data = live_context_breakdown(&agent, messages, anchor);
        data["context_files"] =
            Value::Array(self.files.sources.iter().map(|s| s.as_json()).collect());
        data
    }

    pub fn context_lines(
        &self,
        tools: &[Value],
        messages: u64,
        compressor: &Value,
        grid: bool,
    ) -> Vec<String> {
        let breakdown = self.snapshot(tools, messages, compressor, None);
        let mut lines =
            super::context_breakdown::render_context_breakdown_lines(&breakdown, None, grid);
        let files = render_context_file_lines(&self.files.sources);
        if !files.is_empty() {
            lines.push(String::new());
            lines.extend(files)
        }
        lines
    }
}

/// Compaction replaces both sides of the request together. Keep the old
/// value live until storage has committed the new pair.
#[derive(Default, Clone)]
pub struct RequestState {
    pub prompt: SystemPrompt,
    pub tools: Vec<Value>,
}
impl RequestState {
    pub fn settle(&mut self, rolled_back: bool, replacement: Self) -> String {
        if !rolled_back {
            *self = replacement
        }
        self.prompt.render()
    }
    pub fn build_api_request(
        &self,
        history: &[Value],
        options: &Value,
        ephemeral: &str,
    ) -> Result<Value, String> {
        super::turn_api_request::build_api_request(
            history,
            &self.tools,
            &self.prompt.request_options(options, ephemeral),
        )
    }
}

pub fn format_tools_for_system_message(tools: &[Value]) -> String {
    Value::Array(tools.iter().filter_map(|tool|{
        let f=&tool["function"];
        Some(json!({"name":f["name"].as_str()?,"description":f["description"].as_str().unwrap_or_default(),
            "parameters":f.get("parameters").cloned().unwrap_or_else(||json!({})),"required":null}))
    }).collect()).to_string()
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("AMATERAS_IGNORE_RULES", InputType::Text, None)]
};

crate::hermes_cli::config::readers! {
    Cfg {
        gateway_platforms ["gateway", "platforms"],
        platforms_telegram ["platforms", "telegram"],
    }
}

pub const ORDERED_PROMPT_STATE_FIELDS: &[&str] = &[
    "_cached_system_prompt",
    "_cached_system_prompt_static",
    "_static_rebuild_failed_for",
    "_plugin_system_prompt_sections_snapshot",
    "_plugin_system_prompt_sections_previous",
];

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        system_prompt,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Cfg {
        gateway || {},
        platforms || {},
    }
    Spec {
        append,
        replace,
    }
}

crate::native::inputs::required! {
    Parts {
        context,
        stable,
        volatile,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Names {
        cronjob_manage ["cronjob_manage"],
        kanban_show ["kanban_show"],
        manage_connections ["manage_connections"],
        memory ["memory"],
        session_search ["session_search"],
        skill_manage ["skill_manage"],
        tool_call ["tool_call"],
    }
    Selected {
        cronjob_manage ["cronjob_manage"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Client {
        name => "",
        version => "",
    }
    Merged {
        rich_messages,
    }
}
