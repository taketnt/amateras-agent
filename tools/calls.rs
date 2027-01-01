use crate::Agent;
use serde_json::{json, Value};
pub fn handle_function_call(agent: &mut Agent, function: &Value) -> Value {
    if agent.registered.is_some() {
        return handle_registered(agent, function);
    }
    dispatch(agent, function, || Ok(())).unwrap_or_else(|e| e)
}
/// The callback runs only for an authorized, executable call.
pub(crate) fn dispatch(
    agent: &mut Agent,
    function: &Value,
    before: impl FnOnce() -> Result<(), Value>,
) -> Result<Value, Value> {
    let name = function["name"]
        .as_str()
        .map(crate::session_rules::tool_call_entries::canonical_name);
    if name != Some("todo_list") {
        return Ok(json!({"error":"tool not available"}));
    }
    let Some(args) = function["arguments"]
        .as_str()
        .and_then(|s| serde_json::from_str::<Value>(s).ok())
    else {
        return Ok(json!({"error":"invalid arguments"}));
    };
    if let Err(e) = agent.approvals.authorize("todo_list", &args) {
        return Ok(json!({"error":e}));
    }
    before()?;
    Ok(agent
        .todos
        .call(&args)
        .unwrap_or_else(|e| json!({"error":e})))
}

/// Standalone callers use the same admission and timeout path. The transient
/// frame is never persisted or included in the next conversation request.
fn handle_registered(agent: &mut Agent, function: &Value) -> Value {
    use crate::agent::{
        turn_tool_round::run_tool_round,
        turn_tool_validation::{normalize_tool_args, Slot},
    };
    use std::sync::atomic::{AtomicU64, Ordering};
    static ID: AtomicU64 = AtomicU64::new(1);
    let refuse = |msg: &str| json!({"error":msg,"executed":false});
    let Some(name) = function["name"].as_str() else {
        return refuse("invalid tool name");
    };
    if !agent
        .registered
        .as_ref()
        .is_some_and(|t| t.names().contains(name))
    {
        return refuse("tool not available");
    }
    if agent.interrupts.is_interrupt_requested() {
        return refuse("turn interrupted");
    }
    let text = normalize_tool_args(&function["arguments"]);
    let Ok(args) = serde_json::from_str::<Value>(&text) else {
        return refuse("invalid arguments");
    };
    if !args.is_object() {
        return refuse("invalid arguments");
    }
    let id = format!("standalone-{}", ID.fetch_add(1, Ordering::Relaxed));
    let msg = json!({"role":"assistant","tool_calls":[{"id":id,"type":"function","function":{"name":name,"arguments":text}}]});
    let start = agent.history.len();
    let outcome = run_tool_round(agent, msg, vec![Slot::Run(args)], None);
    let result = agent
        .history
        .get(start + 1)
        .filter(|row| row["tool_call_id"] == id)
        .and_then(|row| row["content"].as_str())
        .map(|text| serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.into())));
    agent.history.truncate(start);
    match (outcome, result) {
        (Ok(_), Some(body)) => body,
        (Err(_), Some(body)) if body["executed"] == false => body,
        _ => json!({"error":"tool round stopped","effect_disposition":"unknown"}),
    }
}

/// Borrowed request context for trusted, explicitly installed host callbacks.
/// Arguments and results can contain private data. Neither is logged here.
#[derive(Clone, Copy)]
pub struct ToolInvocation<'a> {
    pub session: &'a str,
    pub call_id: &'a str,
    pub name: &'a str,
    pub arguments: &'a Value,
    pub via_directory: bool,
}
#[derive(Clone, Copy)]
pub struct ToolResponse<'a> {
    pub invocation: ToolInvocation<'a>,
    pub content: &'a str,
    pub elapsed: std::time::Duration,
    pub failed: bool,
}
pub enum RequestEdit {
    Keep,
    Replace(Value),
    Refuse,
}
type RequestHook = Box<dyn Fn(ToolInvocation<'_>) -> RequestEdit + Send + Sync>;
type StartHook = Box<dyn Fn(ToolInvocation<'_>) + Send + Sync>;
type PostHook = Box<dyn Fn(ToolResponse<'_>) + Send + Sync>;
type TransformHook = Box<dyn Fn(ToolResponse<'_>) -> Option<String> + Send + Sync>;
#[derive(Default)]
pub struct ToolHooks {
    edits: Vec<RequestHook>,
    checks: Vec<RequestHook>,
    starts: Vec<StartHook>,
    posts: Vec<PostHook>,
    transforms: Vec<TransformHook>,
}
fn observed<T>(call: impl FnOnce() -> T) -> Option<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(call)).ok()
}
impl ToolHooks {
    /// Rewriters operate on a private argument object, before scheduling,
    /// schema validation and approval. They cannot select another operation.
    pub fn request(
        mut self,
        hook: impl Fn(ToolInvocation<'_>) -> RequestEdit + Send + Sync + 'static,
    ) -> Self {
        self.edits.push(Box::new(hook));
        self
    }
    /// A mandatory precondition fails closed if it cannot inspect the request.
    pub fn require(
        mut self,
        hook: impl Fn(ToolInvocation<'_>) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.checks.push(Box::new(move |c| {
            if hook(c) {
                RequestEdit::Keep
            } else {
                RequestEdit::Refuse
            }
        }));
        self
    }
    pub fn start(mut self, hook: impl Fn(ToolInvocation<'_>) + Send + Sync + 'static) -> Self {
        self.starts.push(Box::new(hook));
        self
    }
    pub fn post(mut self, hook: impl Fn(ToolResponse<'_>) + Send + Sync + 'static) -> Self {
        self.posts.push(Box::new(hook));
        self
    }
    /// The first replacement wins. Other observers still receive the
    /// unmodified result, and failure accounting retains the original status.
    pub fn transform(
        mut self,
        hook: impl Fn(ToolResponse<'_>) -> Option<String> + Send + Sync + 'static,
    ) -> Self {
        self.transforms.push(Box::new(hook));
        self
    }
    pub(crate) fn rewrite(&self, call: ToolInvocation<'_>) -> Result<Value, Value> {
        let mut args = call.arguments.clone();
        for edit in &self.edits {
            match observed(|| {
                edit(ToolInvocation {
                    arguments: &args,
                    ..call
                })
            }) {
                Some(RequestEdit::Keep) | None => (),
                Some(RequestEdit::Replace(next)) if next.is_object() => args = next,
                Some(RequestEdit::Refuse) => {
                    return Err(json!({"error":"tool request refused","executed":false}))
                }
                _ => return Err(json!({"error":"invalid rewritten arguments","executed":false})),
            }
        }
        Ok(args)
    }
    pub(crate) fn check(&self, call: ToolInvocation<'_>) -> Result<(), &'static str> {
        for guard in &self.checks {
            if !matches!(observed(|| guard(call)), Some(RequestEdit::Keep)) {
                return Err("tool request blocked");
            }
        }
        Ok(())
    }
    pub(crate) fn started(&self, call: ToolInvocation<'_>) {
        for start in &self.starts {
            observed(|| start(call));
        }
    }
    pub(crate) fn completed(&self, response: ToolResponse<'_>) -> Option<String> {
        for post in &self.posts {
            observed(|| post(response));
        }
        self.transforms
            .iter()
            .find_map(|transform| observed(|| transform(response)).flatten())
    }
}
pub fn result_failed(name: &str, raw: &str) -> bool {
    let parsed = serde_json::from_str::<Value>(raw).unwrap_or_default();
    super::results::has_failure_marker(raw)
        || parsed["executed"] == false
        || crate::agent::tool_guardrails::classify_tool_failure(name, Some(raw)).0
        || match &parsed["error"] {
            Value::Null | Value::Bool(false) => false,
            Value::String(s) => !s.trim().is_empty(),
            Value::Object(o) => !o.is_empty(),
            Value::Array(a) => !a.is_empty(),
            Value::Number(n) => n.as_f64() != Some(0.),
            Value::Bool(true) => true,
        }
}

pub fn matches_read_search_tools(value: &str) -> bool {
    matches!(value, "read_file" | "search_files")
}

pub fn matches_agent_loop_tools(value: &str) -> bool {
    matches!(
        value,
        "todo_list" | "memory" | "session_search" | "delegate_task"
    )
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    ParsedResult {
        error,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    EnabledTools {
        tool_call ["tool_call"],
    }
}

crate::native::inputs::assign! {
    DispatchKwargs {
        set_enabled_tools ["enabled_tools"],
        set_turn_id ["turn_id"],
        set_turn_origin ["turn_origin"],
        set_user_task ["user_task"],
    }
}
