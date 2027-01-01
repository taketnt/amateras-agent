use crate::session_rules::tool_call_entries::canonical_name;
use serde_json::{json, Value};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    Alias,
    Bridge,
    Inline,
    Connector,
    ContextEngine,
    MemoryProvider,
}
const INLINE: &[&str] = &[
    "todo_list",
    "message_agent",
    "session_search",
    "memory",
    "clarify",
    "read_terminal",
    "desktop_preview",
    "browser_vault",
    "drive_preview",
    "annotate_preview",
    "read_window_below",
    "gui_tour",
    "set_theme",
    "setup_beat",
    "manage_connections",
    "manage_catalog",
    "setup_mcp",
    "delegate_task",
    "video_read",
];
pub trait Routes {
    fn agent_loop(&self, name: &str) -> bool;
    fn connector(&self, name: &str) -> bool;
    fn context_engine(&self, name: &str) -> bool;
    fn memory_provider(&self, name: &str) -> bool;
}
/// Routing does not grant permission or enable a missing handler.
pub fn pre_registry_route(name: &str, r: &impl Routes) -> Option<Route> {
    if canonical_name(name) != name {
        return Some(Route::Alias);
    }
    if matches!(name, "tool_call" | "tool_search" | "tool_describe") {
        return Some(Route::Bridge);
    }
    if INLINE.contains(&name) || r.agent_loop(name) {
        return Some(Route::Inline);
    }
    if r.connector(name) {
        return Some(Route::Connector);
    }
    if r.context_engine(name) {
        return Some(Route::ContextEngine);
    }
    if r.memory_provider(name) {
        return Some(Route::MemoryProvider);
    }
    None
}
pub fn resolve_invoke_tool_executor(name: &str, r: &impl Routes) -> Option<Route> {
    if matches!(name, "todo_list" | "session_search" | "memory") {
        return Some(Route::Inline);
    }
    if r.memory_provider(name) {
        return Some(Route::MemoryProvider);
    }
    (name != "message_agent" && INLINE.contains(&name)).then_some(Route::Inline)
}
#[derive(Default)]
pub struct InlineToolContext<'a> {
    pub task_id: &'a str,
    pub session_id: &'a str,
    pub tool_call_id: &'a str,
    pub turn_id: &'a str,
    pub api_request_id: &'a str,
    pub conversation_id: &'a str,
}
impl InlineToolContext<'_> {
    pub fn tool_hook_ids(&self) -> Value {
        json!({"task_id":self.task_id,"session_id":self.session_id,"tool_call_id":self.tool_call_id,"turn_id":self.turn_id,"api_request_id":self.api_request_id,"conversation_id":self.conversation_id})
    }
    pub fn event(&self, name: &str, args: &Value, trace: &[Value]) -> Value {
        let mut ids = self.tool_hook_ids();
        ids["tool_name"] = name.into();
        ids["args"] = if args.is_object() {
            args.clone()
        } else {
            json!({})
        };
        ids["middleware_trace"] = trace.to_vec().into();
        ids
    }
}

crate::native::inputs::fields! {
    Args {
        server => "",
        target || "memory",
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Args {
        target ["target"],
    }
    Enabled {
        no_mcp ["no_mcp"],
    }
    Names {
        drive_preview ["drive_preview"],
        tool_call ["tool_call"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Clips {
        parts => {},
    }
}

crate::native::inputs::normalized! {
    Args {
        action_strip ["action"] trim false true => "",
    }
}
