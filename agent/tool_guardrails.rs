//! Deterministic per-turn loop detection. Decisions never execute a tool.
//! A caller must check allows_execution before dispatch and should_halt after it.
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet, VecDeque};
pub const IDEMPOTENT_TOOL_NAMES: &[&str] = &[
    "read_file",
    "search_files",
    "web_search",
    "web_extract",
    "session_search",
    "skill_view",
    "skills_list",
    "browser_snapshot",
    "browser_console",
    "browser_get_images",
    "tool_search",
    "tool_describe",
];
pub const FAILURE_TOLERANT_TOOL_NAMES: &[&str] = &[
    "terminal",
    "execute_code",
    "process_manage",
    "process",
    "browser_navigate",
    "web_extract",
];
pub const PROGRESS_RESET_TOOL_NAMES: &[&str] = &[
    "write_file",
    "patch",
    "terminal",
    "execute_code",
    "browser_click",
    "browser_type",
    "browser_press",
    "browser_navigate",
    "process_manage",
    "process",
    "delegate_task",
    "send_message",
    "cronjob",
    "cronjob_manage",
    "todo",
    "todo_list",
    "memory",
    "skill_manage",
];
pub const READ_ONLY_ACTIONS: &[&str] = &[
    "list", "status", "get", "show", "read", "view", "search", "poll", "wait", "log", "logs",
    "info", "describe",
];
pub const ATTENDED_PLATFORMS: &[&str] = &["cli", "tui", "desktop", "acp", "subagent", "api_server"];
pub const NO_EFFECT_TOOL_NAMES: &[&str] = &[
    "read_file",
    "search_files",
    "session_search",
    "skill_view",
    "skills_list",
    "web_extract",
    "web_search",
    "vision_analyze",
    "browser_snapshot",
    "browser_get_images",
    "browser_console",
    "read_terminal",
    "read_window_below",
    "kanban_show",
    "kanban_list",
    "kanban_attachments",
];
pub const IDENTIFIER_KEYS: &[&str] = &[
    "id",
    "ids",
    "uuid",
    "guid",
    "url",
    "uri",
    "href",
    "link",
    "etag",
    "timestamp",
    "created",
    "updated",
];
pub const STALL_GUARD_IDENTICAL_CALL_THRESHOLD: usize = 3;
pub const IDENTICAL_RESULT_STUB_MIN_CHARS: usize = 512;
pub fn is_stall_guard_repeatable(name: &str) -> bool {
    name == "process_manage" || name.ends_with("_get_result") || name.ends_with("_poll")
}
pub fn is_non_interactive_platform(platform: &str) -> bool {
    !platform.trim().is_empty()
        && !ATTENDED_PLATFORMS.contains(&platform.trim().to_lowercase().as_str())
}
fn boolean(raw: &Value, default: bool) -> bool {
    if let Some(b) = raw.as_bool() {
        return b;
    }
    if let Some(n) = raw.as_f64() {
        return n != 0.;
    }
    match raw
        .as_str()
        .unwrap_or_default()
        .trim()
        .to_lowercase()
        .as_str()
    {
        "true" | "1" | "yes" | "on" | "enabled" => true,
        "false" | "0" | "no" | "off" | "disabled" => false,
        _ => default,
    }
}
fn number(v: &Value, default: usize, min: usize) -> usize {
    v.as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .or_else(|| v.as_str()?.trim().parse().ok())
        .or_else(|| v.as_f64().filter(|&n| n.trunc() >= 0.).map(|n| n as usize))
        .or_else(|| v.as_bool().map(usize::from))
        .filter(|&n| n >= min)
        .unwrap_or(default)
}
#[derive(Clone, Copy, Debug)]
pub struct LoopCapConfig {
    pub max_web_searches: usize,
    pub max_subagents: usize,
}
impl Default for LoopCapConfig {
    fn default() -> Self {
        Self::from_mapping(&Value::Null)
    }
}
impl LoopCapConfig {
    pub fn from_mapping(v: &Value) -> Self {
        Self {
            max_web_searches: number(&v["max_web_searches"], 50, 0),
            max_subagents: number(&v["max_subagents"], 50, 0),
        }
    }
}
#[derive(Clone, Debug)]
pub struct ToolCallGuardrailConfig {
    pub warnings_enabled: bool,
    pub hard_stop_enabled: bool,
    pub non_interactive_hard_stop_enabled: bool,
    pub exact_failure_warn_after: usize,
    pub exact_failure_block_after: usize,
    pub same_tool_failure_warn_after: usize,
    pub same_tool_failure_halt_after: usize,
    pub no_progress_warn_after: usize,
    pub no_progress_block_after: usize,
    pub idempotent_tools: HashSet<String>,
    pub loop_caps: LoopCapConfig,
}
impl Default for ToolCallGuardrailConfig {
    fn default() -> Self {
        Self::from_mapping(&Value::Null, None)
    }
}
impl ToolCallGuardrailConfig {
    pub fn from_mapping(data: &Value, platform: Option<&str>) -> Self {
        let non_interactive = boolean(&data["non_interactive_hard_stop_enabled"], true);
        let threshold = |section: &str, key: &str, flat: &str, default: usize| {
            number(data[section].get(key).unwrap_or(&data[flat]), default, 1)
        };
        Self {
            warnings_enabled: boolean(&data["warnings_enabled"], true),
            hard_stop_enabled: boolean(&data["hard_stop_enabled"], false)
                || non_interactive && platform.is_some_and(is_non_interactive_platform),
            non_interactive_hard_stop_enabled: non_interactive,
            exact_failure_warn_after: threshold(
                "warn_after",
                "exact_failure",
                "exact_failure_warn_after",
                2,
            ),
            exact_failure_block_after: threshold(
                "hard_stop_after",
                "exact_failure",
                "exact_failure_block_after",
                5,
            ),
            same_tool_failure_warn_after: threshold(
                "warn_after",
                "same_tool_failure",
                "same_tool_failure_warn_after",
                3,
            ),
            same_tool_failure_halt_after: threshold(
                "hard_stop_after",
                "same_tool_failure",
                "same_tool_failure_halt_after",
                8,
            ),
            no_progress_warn_after: threshold(
                "warn_after",
                "idempotent_no_progress",
                "no_progress_warn_after",
                2,
            ),
            no_progress_block_after: threshold(
                "hard_stop_after",
                "idempotent_no_progress",
                "no_progress_block_after",
                5,
            ),
            idempotent_tools: IDEMPOTENT_TOOL_NAMES
                .iter()
                .map(|s| s.to_string())
                .collect(),
            loop_caps: LoopCapConfig::from_mapping(&data["loop_caps"]),
        }
    }
}
fn hash(s: &str) -> String {
    format!("{:x}", Sha256::digest(s.as_bytes()))
}
fn canonical(value: &Value) -> String {
    match value {
        Value::Array(a) => format!(
            "[{}]",
            a.iter().map(canonical).collect::<Vec<_>>().join(",")
        ),
        Value::Object(m) => {
            let mut keys = m.keys().collect::<Vec<_>>();
            keys.sort_unstable();
            let parts = keys
                .iter()
                .map(|k| format!("{}:{}", json!(k), canonical(&m[k.as_str()])))
                .collect::<Vec<_>>();
            format!("{{{}}}", parts.join(","))
        }
        _ => value.to_string(),
    }
}
pub fn canonical_tool_args(args: &Value) -> String {
    if args.is_object() {
        canonical(args)
    } else {
        "{}".into()
    }
}
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct ToolCallSignature {
    pub tool_name: String,
    pub args_hash: String,
}
impl ToolCallSignature {
    pub fn from_call(name: &str, args: &Value) -> Self {
        Self {
            tool_name: name.into(),
            args_hash: hash(&canonical_tool_args(args)),
        }
    }
    pub fn to_metadata(&self) -> Value {
        json!({"tool_name":self.tool_name,"args_hash":self.args_hash})
    }
}
#[derive(Clone, Debug)]
pub struct ToolGuardrailDecision {
    pub action: &'static str,
    pub code: &'static str,
    pub message: String,
    pub tool_name: String,
    pub count: usize,
    pub signature: Option<ToolCallSignature>,
}
impl Default for ToolGuardrailDecision {
    fn default() -> Self {
        Self {
            action: "allow",
            code: "allow",
            message: String::new(),
            tool_name: String::new(),
            count: 0,
            signature: None,
        }
    }
}
impl ToolGuardrailDecision {
    pub fn allows_execution(&self) -> bool {
        matches!(self.action, "allow" | "warn")
    }
    pub fn should_halt(&self) -> bool {
        matches!(self.action, "block" | "halt")
    }
    pub fn to_metadata(&self) -> Value {
        let mut data = json!({"action":self.action,"code":self.code,"message":self.message,"tool_name":self.tool_name,"count":self.count});
        if let Some(sig) = &self.signature {
            data["signature"] = sig.to_metadata();
        }
        data
    }
}
fn truth(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::String(s) => !s.is_empty(),
        Value::Number(n) => n.as_f64() != Some(0.),
        Value::Array(a) => !a.is_empty(),
        Value::Object(m) => !m.is_empty(),
    }
}
fn failure_marker(s: &str) -> bool {
    if s.starts_with("Error") {
        return true;
    }
    let head = s.chars().take(600).collect::<String>().to_ascii_lowercase();
    ["\"error\"", "\"failed\""].iter().any(|&token| {
        head.match_indices(token).any(|(i, _)| {
            if head[..i].chars().count() >= 500 {
                return false;
            }
            let Some(rest) = head[i + token.len()..].trim_start().strip_prefix(':') else {
                return true;
            };
            !["null", "false", "0", "\"\"", "[]", "{}"]
                .iter()
                .any(|&empty| {
                    rest.trim_start().strip_prefix(empty).is_some_and(|tail| {
                        tail.trim().is_empty() || tail.trim_start().starts_with([',', '}', ']'])
                    })
                })
        })
    })
}
pub fn classify_tool_failure(name: &str, result: Option<&str>) -> (bool, String) {
    let Some(raw) = result else {
        return (false, String::new());
    };
    let data = serde_json::from_str::<Value>(raw).unwrap_or_default();
    if data["guardrail_refusal"] == true
        || data["declined"] == true
        || !truth(&data["error"])
            && ((name == "write_file" && data.get("bytes_written").is_some())
                || (name == "patch" && data["success"] == true))
    {
        return (false, String::new());
    }
    if name == "terminal" {
        let code = &data["exit_code"];
        return if !code.is_null() && code.as_f64() != Some(0.) {
            (
                true,
                format!(
                    " [exit {}]",
                    code.as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| code.to_string())
                ),
            )
        } else {
            (false, String::new())
        };
    }
    let failed = if data.is_object() {
        let failure = data["success"] == false;
        if name == "memory"
            && failure
            && data["error"]
                .as_str()
                .is_some_and(|s| s.contains("exceed the limit"))
        {
            return (true, " [full]".into());
        }
        (truth(&data["error"]) || truth(&data["message"]))
            && (failure || data.get("error").is_some())
            || matches!(
                data["status"]
                    .as_str()
                    .unwrap_or_default()
                    .to_ascii_lowercase()
                    .as_str(),
                "failed" | "error"
            )
            || data["results"].as_array().is_some_and(|a| {
                !a.is_empty() && a.iter().all(|v| v.is_object() && truth(&v["error"]))
            })
    } else {
        failure_marker(raw)
    };
    (
        failed,
        if failed {
            " [error]".into()
        } else {
            String::new()
        },
    )
}
fn rate_limited(raw: &str) -> bool {
    let matches = |s: &str| {
        let lower = s.to_ascii_lowercase();
        [
            "rate limit",
            "rate_limit",
            "rate-limit",
            "ratelimit",
            "too many requests",
        ]
        .iter()
        .any(|&v| lower.contains(v))
            || lower
                .split(|c: char| !c.is_alphanumeric() && c != '_')
                .any(|s| s == "429")
    };
    let Ok(d) = serde_json::from_str::<Value>(raw) else {
        return matches(&raw.chars().take(500).collect::<String>());
    };
    [
        "retry_after",
        "retryAfter",
        "retry_after_seconds",
        "retry_after_ms",
    ]
    .iter()
    .any(|&k| truth(&d[k]))
        || ["status", "status_code", "code"]
            .iter()
            .any(|&k| d[k] == 429)
        || [&d["error"], &d["error"]["message"], &d["error"]["code"]]
            .iter()
            .filter_map(|v| v.as_str())
            .any(matches)
}
fn strip_ids(v: &mut Value) {
    match v {
        Value::Array(a) => a.iter_mut().for_each(strip_ids),
        Value::Object(m) => {
            m.retain(|k, _| {
                !IDENTIFIER_KEYS.contains(&k.to_lowercase().as_str())
                    && ![
                        "_id", "_ids", "_url", "_uri", "_at", "_ts", "Id", "Ids", "Url", "At",
                    ]
                    .iter()
                    .any(|&s| k.ends_with(s))
            });
            m.values_mut().for_each(strip_ids);
        }
        _ => {}
    }
}
fn result_hash(raw: &str, name: &str, replay: bool) -> String {
    let Some(mut parsed) = serde_json::from_str::<Value>(raw)
        .ok()
        .filter(|v| !v.is_null())
    else {
        return hash(raw);
    };
    if replay {
        strip_ids(&mut parsed);
    } else if name == "execute_code" {
        if let Some(obj) = parsed.as_object_mut() {
            obj.remove("duration_seconds");
        }
        if let Some(obj) = parsed.get_mut("kernel").and_then(Value::as_object_mut) {
            obj.remove("execution_count");
        }
    }
    hash(&canonical(&parsed))
}
fn ordinal(count: usize) -> String {
    let suffix = if (11..=13).contains(&(count % 100)) {
        "th"
    } else {
        match count % 10 {
            1 => "st",
            2 => "nd",
            3 => "rd",
            _ => "th",
        }
    };
    format!("{count}{suffix}")
}
fn decision(
    sig: &ToolCallSignature,
    action: &'static str,
    code: &'static str,
    count: usize,
    extra: usize,
) -> ToolGuardrailDecision {
    let tool_name = &sig.tool_name;
    let cap = extra;
    let period = extra;
    let ordinal_count = ordinal(count);
    let message=match code{
        "repeated_exact_failure_steer" => format!("Not run again: this is attempt {count} of the exact same {tool_name} call with identical arguments, and every run failed the same way. Repeating it will not change the outcome. Change your approach (different arguments or a different tool) or answer the user with what you already have."),
"idempotent_no_progress_steer" => format!("Not run again: this is attempt {count} of the exact same {tool_name} call with identical arguments, and every run returned the same result (already above). Repeating it will not change the outcome. Change your approach (different arguments or a different tool) or answer the user with what you already have."),
"repeated_successful_call_steer" => format!("Not run again: this is attempt {count} of the exact same {tool_name} call with identical arguments; it already succeeded, so the action is done and running it again would only duplicate its effect. Take the next step or answer the user."),
"same_tool_failure_halt" => format!("Stopped {tool_name}: it failed {count} times this turn. Stop retrying the same failing tool path and choose a different approach."),
"repeated_exact_failure_warning" => format!("{tool_name} has failed {count} times with identical arguments. This looks like a loop; inspect the error and change strategy instead of retrying it unchanged."),
"idempotent_no_progress_warning" => format!("{tool_name} returned the same result {count} times. Use the result already provided or change the query instead of repeating it unchanged."),
"identical_call_streak_steer" => format!("This is the {ordinal_count} consecutive identical call to {tool_name}: you have now made it {count} times in a row with identical arguments and it returned the same result each time. Repeating it will not change the outcome. Change your approach (different arguments or a different tool) or answer the user with what you already have."),
"identical_cycle_steer" => format!("You have now repeated the same cycle of {period} tool calls (ending with {tool_name}) {count} times with identical arguments and identical results. Repeating it will not change the outcome. Change your approach (different arguments or a different tool) or answer the user with what you already have."),
"loop_web_search_cap" => format!("Blocked web_search: this turn has already made {cap} web searches, the per-turn limit. This looks like a runaway search loop. Work with the results you already have and give the user your answer."),
"loop_subagent_cap" => format!("Blocked delegate_task: this turn has already spawned {count} subagents (limit {cap}). This looks like a runaway delegation loop. Finish the work with the results you have and answer the user."),
        "same_tool_failure_warning"=>format!("{tool_name} failed {count} times this turn. Inspect the latest error, verify your assumptions and try different arguments, a narrower query or an absolute path. Report external blockers after a diagnostic attempt."),
        _=>String::new(),
    };
    ToolGuardrailDecision {
        action,
        code,
        count,
        tool_name: tool_name.clone(),
        signature: Some(sig.clone()),
        message,
    }
}

#[derive(Default, Clone, Debug)]
pub struct IdenticalCallObservation {
    pub notice: Option<String>,
    pub stub: Option<String>,
    pub kind: Option<&'static str>,
    pub steer: Option<ToolGuardrailDecision>,
}
#[derive(Default)]
pub struct ToolCallGuardrailController {
    pub config: ToolCallGuardrailConfig,
    exact: HashMap<ToolCallSignature, usize>,
    failing: HashMap<String, HashSet<ToolCallSignature>>,
    progress: HashSet<ToolCallSignature>,
    unchanged: HashMap<ToolCallSignature, (String, usize)>,
    successful: Option<(ToolCallSignature, String, usize)>,
    halt: Option<ToolGuardrailDecision>,
    streak: Option<(ToolCallSignature, String, usize)>,
    first_id: String,
    first_len: usize,
    dropped: bool,
    history: VecDeque<(ToolCallSignature, String)>,
    paths: HashMap<String, String>,
    searches: usize,
    subagents: usize,
}
fn action(args: &Value) -> String {
    args["action"]
        .as_str()
        .unwrap_or_default()
        .trim()
        .to_lowercase()
}
fn spawn_count(args: &Value) -> usize {
    if matches!(action(args).as_str(), "list" | "steer" | "stop") {
        return 0;
    }
    args["tasks"]
        .as_array()
        .map_or(1, |tasks| tasks.len().max(1))
}
fn extend_streak(
    streak: &mut Option<(ToolCallSignature, String, usize)>,
    sig: &ToolCallSignature,
    digest: String,
) -> usize {
    if let Some((last, h, n)) = streak {
        if last == sig && *h == digest {
            *n += 1;
            return *n;
        }
    }
    *streak = Some((sig.clone(), digest, 1));
    1
}
impl ToolCallGuardrailController {
    pub fn new(config: ToolCallGuardrailConfig) -> Self {
        Self {
            config,
            ..Self::default()
        }
    }
    pub fn reset_for_turn(&mut self) {
        *self = Self::new(std::mem::take(&mut self.config));
    }
    pub fn halt_decision(&self) -> Option<&ToolGuardrailDecision> {
        self.halt.as_ref()
    }
    fn track_success(&self, name: &str, args: &Value) -> bool {
        !self.config.idempotent_tools.contains(name)
            && !NO_EFFECT_TOOL_NAMES.contains(&name)
            && !FAILURE_TOLERANT_TOOL_NAMES.contains(&name)
            && !is_stall_guard_repeatable(name)
            && name != "computer_use"
            && !name
                .rsplit("__")
                .next()
                .unwrap_or_default()
                .starts_with("browser_")
            && !READ_ONLY_ACTIONS.contains(&action(args).as_str())
    }
    pub fn before_call(&mut self, name: &str, args: &Value) -> ToolGuardrailDecision {
        let sig = ToolCallSignature::from_call(name, args);
        if self.successful.as_ref().is_none_or(|v| v.0 != sig) {
            self.successful = None;
        } else if self.track_success(name, args) {
            if let Some((_, _, count)) = self.successful.as_mut() {
                if *count >= self.config.no_progress_block_after {
                    *count += 1;
                    return decision(&sig, "steer", "repeated_successful_call_steer", *count, 0);
                }
            }
        }
        if !self.progress.contains(&sig) {
            if let Some(count) = self.exact.get_mut(&sig) {
                if *count >= self.config.exact_failure_block_after {
                    *count += 1;
                    return decision(&sig, "steer", "repeated_exact_failure_steer", *count, 0);
                }
            }
        }
        if self.config.idempotent_tools.contains(name) {
            if let Some((_, count)) = self.unchanged.get_mut(&sig) {
                if *count >= self.config.no_progress_block_after {
                    *count += 1;
                    return decision(&sig, "steer", "idempotent_no_progress_steer", *count, 0);
                }
            }
        }
        let caps = self.config.loop_caps;
        let limit = match name {
            "web_search" => Some((
                caps.max_web_searches,
                &mut self.searches,
                1,
                "loop_web_search_cap",
            )),
            "delegate_task" => Some((
                caps.max_subagents,
                &mut self.subagents,
                spawn_count(args),
                "loop_subagent_cap",
            )),
            _ => None,
        };
        if let Some((cap, count, increment, code)) = limit {
            // Match the upstream per-dispatch check before adding this batch.
            if cap > 0 && increment > 0 && *count >= cap {
                let verdict = decision(&sig, "block", code, *count, cap);
                self.halt = Some(verdict.clone());
                return verdict;
            }
            *count = count.saturating_add(increment);
        }
        decision(&sig, "allow", "allow", 0, 0)
    }
    pub fn after_call(
        &mut self,
        name: &str,
        args: &Value,
        result: Option<&str>,
        failed: Option<bool>,
    ) -> ToolGuardrailDecision {
        let sig = ToolCallSignature::from_call(name, args);
        let failed = failed.unwrap_or_else(|| classify_tool_failure(name, result).0);
        let raw = result.unwrap_or_default();
        let c = &self.config;
        if failed {
            self.successful = None;
            if self.progress.remove(&sig) {
                self.exact.remove(&sig);
            }
            let exact = self.exact.entry(sig.clone()).or_default();
            *exact += 1;
            let failures = self.failing.entry(name.to_owned()).or_default();
            failures.insert(sig.clone());
            let same = failures.len();
            self.unchanged.remove(&sig);
            if c.hard_stop_enabled
                && !FAILURE_TOLERANT_TOOL_NAMES.contains(&name)
                && same >= c.same_tool_failure_halt_after
            {
                let verdict = decision(&sig, "halt", "same_tool_failure_halt", same, 0);
                self.halt = Some(verdict.clone());
                return verdict;
            }
            if c.warnings_enabled && *exact >= c.exact_failure_warn_after && !rate_limited(raw) {
                return decision(&sig, "warn", "repeated_exact_failure_warning", *exact, 0);
            }
            if c.warnings_enabled && same >= c.same_tool_failure_warn_after {
                return decision(&sig, "warn", "same_tool_failure_warning", same, 0);
            }
            return decision(&sig, "allow", "allow", *exact, 0);
        }
        self.exact.remove(&sig);
        self.failing.remove(name);
        if PROGRESS_RESET_TOOL_NAMES.contains(&name) {
            self.progress.extend(self.exact.keys().cloned());
            self.failing.clear();
            self.unchanged.clear();
        }
        if self.track_success(name, args) {
            extend_streak(&mut self.successful, &sig, result_hash(raw, name, true));
        } else {
            self.successful = None;
        }
        if !c.idempotent_tools.contains(name) {
            self.unchanged.remove(&sig);
            return decision(&sig, "allow", "allow", 0, 0);
        }
        let digest = result_hash(raw, name, false);
        let count = self
            .unchanged
            .get(&sig)
            .filter(|(h, _)| *h == digest)
            .map_or(1, |(_, n)| n + 1);
        self.unchanged.insert(sig.clone(), (digest, count));
        if c.warnings_enabled && count >= c.no_progress_warn_after {
            return decision(&sig, "warn", "idempotent_no_progress_warning", count, 0);
        }
        decision(&sig, "allow", "allow", count, 0)
    }
    pub fn detect_identical_cycle(&self) -> Option<(usize, usize)> {
        let len = self.history.len();
        for period in 2..=4 {
            if len < period * STALL_GUARD_IDENTICAL_CALL_THRESHOLD {
                continue;
            }
            let end = len - period;
            let mut laps = 1;
            while let Some(start) = end.checked_sub(period * laps) {
                if !(0..period).all(|i| self.history[start + i] == self.history[end + i]) {
                    break;
                }
                laps += 1;
            }
            if laps >= STALL_GUARD_IDENTICAL_CALL_THRESHOLD
                && (end..len).any(|i| !is_stall_guard_repeatable(&self.history[i].0.tool_name))
            {
                return Some((period, laps));
            }
        }
        None
    }
    pub fn observe_call(
        &mut self,
        name: &str,
        args: &Value,
        result: Option<&str>,
        id: &str,
        failed: bool,
    ) -> IdenticalCallObservation {
        let sig = ToolCallSignature::from_call(name, args);
        let mut out = IdenticalCallObservation::default();
        let mut count = 0;
        if let Some(raw) = result {
            let digest = result_hash(raw, name, false);
            count = extend_streak(&mut self.streak, &sig, digest.clone());
            if self.history.len() == 64 {
                self.history.pop_front();
            }
            self.history.push_back((sig.clone(), digest));
        } else {
            self.streak = None;
            self.history.clear();
        }
        if count < 2 {
            self.first_id = id.into();
            self.first_len = result.map_or(0, |s| s.chars().count());
            self.dropped = false;
        }
        if count >= STALL_GUARD_IDENTICAL_CALL_THRESHOLD && !is_stall_guard_repeatable(name) {
            out.kind = Some("identical_call_streak");
            out.notice=Some(format!("[amateras note: this is the {} consecutive identical call to {name} returning the same result. Change arguments, use a different tool, or proceed with what you have.]",ordinal(count)));
            if count >= self.config.no_progress_block_after {
                out.steer = Some(decision(
                    &sig,
                    "steer",
                    "identical_call_streak_steer",
                    count,
                    0,
                ));
            }
        } else if let Some((period, laps)) = self.detect_identical_cycle() {
            out.kind = Some("identical_cycle");
            out.notice=Some(format!("[amateras note: the last {laps} rounds repeated the same cycle of {period} tool calls ending with {name}. Change course.]"));
            if laps >= self.config.no_progress_block_after {
                out.steer = Some(decision(
                    &sig,
                    "steer",
                    "identical_cycle_steer",
                    laps,
                    period,
                ));
            }
        } else if !failed
            && self.successful.as_ref().is_some_and(|(previous, _, n)| {
                *previous == sig && *n >= STALL_GUARD_IDENTICAL_CALL_THRESHOLD
            })
        {
            out.kind = Some("identical_success_streak");
            out.notice=Some(format!("[amateras note: repeated identical calls to {name} have succeeded. The action is already done. Move on to the next step or report back.]"));
        }
        if let Some(d) = &out.steer {
            out.notice = Some(toolguard_note(d));
        }
        if count >= 2
            && !failed
            && result.is_some_and(|s| s.chars().count() >= IDENTICAL_RESULT_STUB_MIN_CHARS)
        {
            if self.dropped {
                self.dropped = false;
                self.first_id = id.into();
            } else {
                let mut preview = canonical_tool_args(args);
                if preview.chars().count() > 120 {
                    preview = preview.chars().take(120).collect::<String>() + "…";
                }
                let ref_id = if self.first_id.is_empty() {
                    String::new()
                } else {
                    format!(" (tool_call_id {})", self.first_id)
                };
                let mut stub=format!("[amateras note: this result is identical to the {name} result earlier this turn{ref_id}. Args: {preview}]");
                if let Some(path) = self.paths.get(&self.first_id) {
                    stub.push_str(&format!("\n[The referenced result was persisted to: {path}. Use read_file for full content.]"));
                }
                out.stub = Some(stub);
            }
        }
        out
    }
    pub fn record_persisted_result(&mut self, id: &str, path: &str) {
        if !id.is_empty() && !path.is_empty() {
            self.paths.insert(id.into(), path.into());
        }
    }
    pub fn release_dropped_result(&mut self, messages: &[Value]) {
        let Some((sig, digest, _)) = &self.streak else {
            return;
        };
        if self.first_len < IDENTICAL_RESULT_STUB_MIN_CHARS
            || self.paths.contains_key(&self.first_id)
        {
            return;
        }
        self.dropped = !messages.iter().any(|m| {
            !self.first_id.is_empty()
                && m["role"] == "tool"
                && m["tool_call_id"] == self.first_id
                && m["content"].as_str().is_some_and(|raw| {
                    raw.chars().count() >= self.first_len
                        && result_hash(
                            &raw.chars().take(self.first_len).collect::<String>(),
                            &sig.tool_name,
                            false,
                        ) == *digest
                })
        });
    }
}

pub fn toolguard_note(d: &ToolGuardrailDecision) -> String {
    let label = match d.action {
        "halt" => "Tool loop hard stop",
        "steer" => "Tool loop steer",
        _ => "Tool loop warning",
    };
    format!("[{label}: {}; count={}; {}]", d.code, d.count, d.message)
}
pub fn toolguard_synthetic_result(d: &ToolGuardrailDecision) -> String {
    let mut body = json!({"error":d.message,"guardrail":d.to_metadata(),"executed":false});
    if d.action == "steer" {
        body["error"] = toolguard_note(d).into();
        body["guardrail_refusal"] = true.into();
    }
    body.to_string()
}
pub fn append_tool_result_note(mut result: Value, note: &str) -> Value {
    match &mut result {
        Value::Array(parts) => parts.push(json!({"type":"text","text":note})),
        Value::String(s) => {
            s.push_str("\n\n");
            s.push_str(note);
        }
        Value::Null => return format!("\n\n{note}").into(),
        Value::Object(map) => {
            if let Some(parts) = map.get_mut("content").and_then(Value::as_array_mut) {
                if parts.iter().any(|p| {
                    matches!(
                        p["type"].as_str(),
                        Some("image" | "image_url" | "input_image")
                    )
                }) {
                    parts.push(json!({"type":"text","text":note}));
                }
            }
        }
        _ => {}
    }
    result
}
pub fn append_toolguard_guidance(result: Value, d: &ToolGuardrailDecision) -> Value {
    if matches!(d.action, "warn" | "halt") && !d.message.is_empty() {
        append_tool_result_note(result, &toolguard_note(d))
    } else {
        result
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    ToolCallSignature {
        tool_name,
        args_hash,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        exit_code,
        loop_caps,
        message,
        success,
    }
}

pub const STALL_GUARD_MAX_CYCLE_PERIOD: usize = 4;
pub const RESULT_STUB_ARGS_PREVIEW_CHARS: usize = 120;
pub const DEFAULT_MAX_WEB_SEARCHES_PER_TURN: usize = 50;
pub const DEFAULT_MAX_SUBAGENTS_PER_TURN: usize = 50;

crate::native::inputs::required! {
    Flags {
        non_interactive_hard_stop_enabled,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Data {
        error ["error"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Data {
        error_or_message ["error", "message"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Args {
        tasks,
    }
    Cleaned {
        kernel,
    }
}

crate::native::inputs::assign! {
    Cleaned {
        set_kernel ["kernel"],
    }
    Flags {
        set_hard_stop_enabled ["hard_stop_enabled"] => true,
    }
}

crate::native::inputs::checks! {
    Data {
        success_is_false ["success"] eq => false,
    }
}

crate::native::inputs::normalized! {
    Args {
        action_strip_lower ["action"] trim_lower true true => "",
    }
}
