//! Session fork planning and cancellation. Never starts a model or invokes a tool.
use serde_json::Value;
use std::collections::BTreeSet;
pub const PLUGIN_FORK_TASK: &str = "plugin_fork";
pub const DEFAULT_MAX_ITERATIONS: i64 = 8;
pub const MAX_ITERATIONS: i64 = 16;
pub const MAX_PROMPT_CHARS: usize = 8192;
pub const MAX_TIMEOUT_SECONDS: f64 = 1800.0;
pub fn current_turn_origin(origin: &str) -> Option<&str> {
    origin.starts_with("plugin_fork:").then_some(origin)
}
pub fn fork_tool_allowlist(
    owned: &BTreeSet<String>,
    inline: &BTreeSet<String>,
) -> BTreeSet<String> {
    owned
        .difference(inline)
        .filter(|name| !name.is_empty() && name.as_str() != "tool_call")
        .cloned()
        .collect()
}
/// Supplied by the trusted plugin registry, independently of request arguments.
pub struct Parent {
    pub plugin_id: String,
    pub profile: String,
    pub turn_id: String,
    pub fenced: bool,
    pub owns_fork_capability: bool,
    pub owned_tasks: BTreeSet<String>,
    pub owned_tools: BTreeSet<String>,
    pub advertised: BTreeSet<String>,
    pub deferred: BTreeSet<String>,
    pub inline_routes: BTreeSet<String>,
}
impl Parent {
    fn permits(&self, tools: &BTreeSet<String>, task: Option<&str>) -> bool {
        !self.fenced
            && self.owns_fork_capability
            && !self.plugin_id.is_empty()
            && !self.turn_id.is_empty()
            && !self.profile.is_empty()
            && task.is_none_or(|s| self.owned_tasks.contains(s))
            && tools.is_subset(&fork_tool_allowlist(&self.owned_tools, &self.inline_routes))
            && tools.iter().all(|s| {
                self.advertised.contains(s)
                    || (self.advertised.contains("tool_call") && self.deferred.contains(s))
            })
    }
}
pub struct Plan {
    pub prompt: String,
    pub tools: BTreeSet<String>,
    pub task: Option<String>,
    pub max_iterations: i64,
    pub input_budget: Option<i64>,
    pub timeout: Option<f64>,
}
pub struct PluginForkHandle {
    plugin: String,
    profile: String,
    turn: String,
    plan: Plan,
    started: Option<f64>,
    outcome: &'static str,
    result: Option<String>,
    actions: Vec<String>,
}
/// The host consumes a one-use lease bound to the parent, plugin and prompt.
pub fn start_session_fork(
    parent: &Parent,
    request: &Value,
    take_lease: impl FnOnce(&Parent, &str) -> bool,
) -> Result<PluginForkHandle, &'static str> {
    let prompt = request["prompt"]
        .as_str()
        .filter(|s| !s.trim().is_empty() && s.chars().count() <= MAX_PROMPT_CHARS)
        .ok_or("invalid_prompt")?;
    let mut tools = BTreeSet::new();
    if let Some(raw) = request.get("tools") {
        for item in raw.as_array().ok_or("invalid_tools")? {
            tools.insert(item.as_str().ok_or("invalid_tool")?.to_owned());
        }
    }
    let task = match &request["task"] {
        Value::Null => None,
        Value::String(s) => Some(s.clone()),
        _ => return Err("invalid_task"),
    };
    if !parent.permits(&tools, task.as_deref()) || !take_lease(parent, prompt) {
        return Err("fork_refused");
    }
    let timeout = request["timeout"]
        .as_f64()
        .or_else(|| request["timeout"].as_str()?.parse().ok())
        .filter(|v| *v > 0.0)
        .map(|v| v.min(MAX_TIMEOUT_SECONDS));
    let plan = Plan {
        prompt: prompt.into(),
        tools,
        task,
        timeout,
        max_iterations: request["max_iterations"]
            .as_i64()
            .unwrap_or(DEFAULT_MAX_ITERATIONS)
            .clamp(1, MAX_ITERATIONS),
        input_budget: request["input_budget"].as_i64().map(|v| v.max(1)),
    };
    Ok(PluginForkHandle {
        plugin: parent.plugin_id.clone(),
        profile: parent.profile.clone(),
        turn: parent.turn_id.clone(),
        plan,
        started: None,
        outcome: "running",
        result: None,
        actions: vec![],
    })
}
impl PluginForkHandle {
    pub fn origin(&self) -> String {
        format!("{PLUGIN_FORK_TASK}:{}", self.plugin)
    }
    pub fn done(&self) -> bool {
        self.outcome != "running"
    }
    pub fn cancelled(&self) -> bool {
        matches!(self.outcome, "cancelled" | "superseded")
    }
    pub fn outcome(&self) -> &str {
        self.outcome
    }
    pub fn result(&self) -> Option<&str> {
        self.result.as_deref()
    }
    pub fn actions(&self) -> &[String] {
        &self.actions
    }
    pub fn cancel(&mut self) {
        if !self.done() {
            self.outcome = "cancelled"
        }
    }
    pub fn supersede(&mut self) {
        if !self.done() {
            self.outcome = "superseded"
        }
    }
    pub fn check(&mut self, parent: Option<&Parent>, now: f64) -> bool {
        if self.done() {
            return false;
        }
        if !now.is_finite() || self.started.is_some_and(|t| now < t) {
            self.outcome = "error"
        } else if self
            .started
            .zip(self.plan.timeout)
            .is_some_and(|(s, t)| now - s >= t)
        {
            self.outcome = "timeout"
        } else if let Some(p) = parent {
            if p.plugin_id != self.plugin
                || p.profile != self.profile
                || p.turn_id != self.turn
                || !p.permits(&self.plan.tools, self.plan.task.as_deref())
            {
                self.cancel()
            }
        } else {
            self.outcome = "refused:parent_gone"
        }
        !self.done()
    }
    pub fn begin(&mut self, parent: &Parent, now: f64) -> Option<&Plan> {
        if self.started.is_some() || !self.check(Some(parent), now) {
            return None;
        }
        self.started = Some(now);
        Some(&self.plan)
    }
    /// This only checks fork scope. Per-operation tool approval remains mandatory.
    pub fn allows_tool(&mut self, parent: &Parent, now: f64, name: &str) -> bool {
        self.started.is_some() && self.check(Some(parent), now) && self.plan.tools.contains(name)
    }
    pub fn settle(
        &mut self,
        parent: &Parent,
        now: f64,
        response: &Value,
        exhausted: bool,
        snapshot: &[Value],
        messages: &[Value],
    ) {
        if self.started.is_none() || !self.check(Some(parent), now) {
            return;
        }
        if response.as_object().is_some_and(|o| !o.is_empty()) && response["failed"] != true {
            self.outcome = "ok";
            self.result = response["final_response"].as_str().map(String::from);
        } else {
            self.outcome = if exhausted {
                "budget_exhausted"
            } else {
                "error"
            }
        }
        self.actions = tool_calls_after(messages, snapshot, &self.plan.tools);
    }
}
fn calls(messages: &[Value]) -> impl Iterator<Item = &Value> {
    messages
        .iter()
        .flat_map(|row| row["tool_calls"].as_array().into_iter().flatten())
}
pub fn tool_calls_after(
    messages: &[Value],
    snapshot: &[Value],
    allowed: &BTreeSet<String>,
) -> Vec<String> {
    let seen: BTreeSet<_> = calls(snapshot).filter_map(|tc| tc["id"].as_str()).collect();
    let mut actions = Vec::new();
    for row in messages.iter().filter(|row| row["role"] == "assistant") {
        for tc in calls(std::slice::from_ref(row)) {
            if tc["id"].as_str().is_some_and(|id| seen.contains(id)) {
                continue;
            }
            let function = &tc["function"];
            let Some(mut name) = function["name"].as_str() else {
                continue;
            };
            let args: Value;
            if name == "tool_call" {
                args = serde_json::from_str(function["arguments"].as_str().unwrap_or(""))
                    .unwrap_or_default();
                let entry = match args.get("calls") {
                    None => &args,
                    Some(Value::Array(a)) if a.len() == 1 => &a[0],
                    _ => continue,
                };
                let Some(n) = entry["name"].as_str() else {
                    continue;
                };
                name = n;
            }
            if allowed.contains(name) {
                actions.push(name.into())
            }
        }
    }
    actions
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        failed,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Schema {
        function,
        type_field ["type"],
    }
}

crate::native::inputs::required! {
    Tool {
        function,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Fn {
        arguments,
        name,
        parameters,
    }
    Tc {
        function || {},
        id,
    }
}
