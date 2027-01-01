use super::registry::{Check, Key, Registry, State};
pub const HEARTBEAT_INTERVAL: u64 = 30;
pub const STALE_IDLE_SECONDS: u64 = 15 * HEARTBEAT_INTERVAL;
pub const STALE_IN_TOOL_SECONDS: u64 = 40 * HEARTBEAT_INTERVAL;
pub const STALE_RESULT_GRACE_SECONDS: u64 = 2;
pub const LIVENESS_POLL_SECONDS: u64 = 5;
pub fn preview_goal(goal: &str) -> String {
    let text = goal.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() <= 220 {
        return text;
    }
    let short: String = text.chars().take(219).collect();
    format!("{}…", short.trim_end())
}
#[derive(Debug, PartialEq, Eq)]
pub enum Signal {
    Healthy,
    BudgetWarning,
    Stale,
    Stopped,
    Timeout,
}
pub struct ChildRun {
    key: Key,
    started: u64,
    progress: u64,
    last_poll: u64,
    fingerprint: String,
    warned: bool,
    timeout: Option<u64>,
}
impl ChildRun {
    pub fn observe(registry: &Registry, key: &Key, timeout: Option<u64>) -> Check<Self> {
        let row = registry.lookup(key)?;
        if row.state != State::Running {
            return Err("child not running");
        }
        let started = row.started_at.ok_or("missing start time")?;
        Ok(Self {
            key: key.clone(),
            started,
            progress: started,
            last_poll: started,
            fingerprint: String::new(),
            warned: false,
            timeout,
        })
    }
    pub fn tick(
        &mut self,
        registry: &Registry,
        now: u64,
        fingerprint: &str,
        in_tool: bool,
    ) -> Check<Signal> {
        if registry.lookup(&self.key)?.state != State::Running {
            return Ok(Signal::Stopped);
        }
        if now < self.last_poll {
            return Err("non-monotonic child clock");
        }
        self.last_poll = now;
        if self.fingerprint != fingerprint {
            self.progress = now;
            self.fingerprint = fingerprint.to_string()
        }
        let elapsed = now - self.started;
        if self.timeout.is_some_and(|t| elapsed >= t) {
            return Ok(Signal::Timeout);
        }
        let limit = if in_tool {
            STALE_IN_TOOL_SECONDS
        } else {
            STALE_IDLE_SECONDS
        };
        if now - self.progress >= limit {
            return Ok(Signal::Stale);
        }
        if !self.warned && self.timeout.is_some_and(|t| elapsed >= t - t / 5) {
            self.warned = true;
            return Ok(Signal::BudgetWarning);
        }
        Ok(Signal::Healthy)
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct SchemaOutcome {
        schema: Option<std::collections::BTreeMap<String, serde_json::Value>>,
        valid: Option<bool>,
        errors: Vec<String>,
        retries: i64,
    }
}

crate::native::inputs::fields! {
    Msg {
        content => "",
        role,
        tool_call_id,
        tool_calls || [],
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        error => "",
        failure_reason,
        summary,
    }
    Result {
        api_calls => 0,
        completed => false,
        current_turn_user_idx,
        failed,
        failure_reason,
        failure_resets_at,
        final_response || "",
        interrupted => false,
        pending_steer,
        stale_stop_seconds ["_stale_stop_seconds"],
        usage_limit,
    }
}

pub const HEARTBEAT_STALE_CYCLES_IDLE: usize = 15;
pub const HEARTBEAT_STALE_CYCLES_IN_TOOL: usize = 40;
pub const BUDGET_WARNING_FRACTION: f64 = 0.8;
pub const ROSTER_GOAL_MAX: usize = 220;

crate::native::inputs::fields! {
    @module runtime_inputs;
    ChildSummary {
        api_call_count => 0,
        current_tool,
        last_activity_desc => "",
        last_activity_ts,
        max_iterations => 0,
    }
    Overrides {
        extra_body,
    }
    OwnerSessionRecord {
        profile_home,
    }
    RetryResult {
        api_calls => 0,
        final_response || "",
        messages,
    }
    Scope {
        service_tier,
        speed,
    }
    SettledResult {
        interrupted,
    }
    Summary {
        api_call_count,
        current_tool,
        last_activity_ts,
    }
}

crate::native::inputs::required! {
    Entry {
        duration_seconds,
        failure_reason,
        status,
        summary,
    }
    LastSeen {
        iter,
        stale,
        tool,
        ts,
    }
    Result {
        usage_limit,
    }
    Resumed {
        cwd,
    }
    Scope {
        service_tier,
    }
    Tc {
        id,
    }
    WorktreeInfo {
        path,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Result {
        failed_or_error ["failed", "error"],
    }
    Turn {
        failed_or_error_or_interrupted_or_completed ["failed", "error", "interrupted", "completed"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Fn {
        arguments => "",
    }
    Reasoning {
        effort,
        enabled => true,
    }
    Resumed {
        worktree,
    }
    Retained {
        resume => {},
    }
    Tc {
        function => {},
        id,
    }
    Turn {
        completed,
        error,
        failed,
        interrupted,
    }
    WorkerThreadHolder {
        t,
    }
}

crate::native::inputs::assign! {
    CompleteKwargs {
        set_cost_usd ["cost_usd"],
        set_failure_reason ["failure_reason"],
    }
    Entry {
        set_cost_status ["cost_status"],
        set_cost_usd ["cost_usd"],
        set_effect_fence ["effect_fence"],
        set_error ["error"],
        set_failure_reason ["failure_reason"],
        set_failure_resets_at ["failure_resets_at"],
        set_handed_off_processes ["handed_off_processes"],
        set_missed_steer ["missed_steer"],
        set_orphaned_processes ["orphaned_processes"],
        set_route ["route"],
        set_schema_errors ["schema_errors"],
        set_schema_note ["schema_note"],
        set_schema_retries ["schema_retries"],
        set_schema_valid ["schema_valid"],
        set_stale_paths ["stale_paths"],
        set_summary ["summary"],
        set_unread_completions ["unread_completions"],
        set_usage_limit ["usage_limit"],
    }
    EntryDict {
        set_worktree ["worktree"],
    }
    LastSeen {
        set_ts ["ts"],
    }
    Result {
        set_api_calls ["api_calls"],
        set_final_response ["final_response"],
        set_messages ["messages"],
        set_pending_steer ["pending_steer"],
    }
    SettledResult {
        set_stale_stop_seconds ["_stale_stop_seconds"],
    }
    WorkerThreadHolder {
        set_t ["t"],
    }
}

crate::native::inputs::checks! {
    Entry {
        has_failure_reason ["failure_reason"] truthy,
        has_summary ["summary"] truthy,
    }
    Msg {
        role_is_assistant ["role"] eq => "assistant",
        role_is_tool ["role"] eq => "tool",
    }
    Result {
        has_error ["error"] truthy,
        has_failed ["failed"] truthy,
    }
    Scope {
        has_service_tier ["service_tier"] truthy,
        speed_is_fast ["speed"] eq => "fast",
    }
    Tc {
        has_id ["id"] truthy,
    }
    Turn {
        completed_is_false ["completed"] eq => false,
    }
}
