//! Per-parent event relay, isolated from UI, dispatch and network code.
use super::redaction::{redact_child_text, redact_child_value, Scrub};
use serde_json::{json, Value};
use std::collections::HashMap;
pub const SUBAGENT_FAILURE_STATUSES: [&str; 3] = ["failed", "error", "timeout"];
pub fn normalize_event(k: &str) -> Option<&'static str> {
    match k {
        "_thinking" | "reasoning.available" | "delegate.task_thinking" => Some("subagent.thinking"),
        "tool.started" | "delegate.tool_started" => Some("subagent.tool"),
        "tool.completed" | "delegate.tool_completed" => Some("subagent.tool_completed"),
        "subagent_progress" | "delegate.task_progress" => Some("subagent.progress"),
        "subagent.spawn_requested" => Some("subagent.spawn_requested"),
        "subagent.start" => Some("subagent.start"),
        "subagent.complete" => Some("subagent.complete"),
        "subagent.text" => Some("subagent.text"),
        _ => None,
    }
}
pub fn child_task_message(goal: &str, context: Option<&str>) -> String {
    context.filter(|s| !s.trim().is_empty()).map_or_else(
        || goal.into(),
        |s| format!("CONTEXT:\n{s}\n\nTASK:\n{goal}"),
    )
}
pub fn build_child_system_prompt(
    workspace: Option<&str>,
    context: &str,
    role: &str,
    depth: usize,
    max_depth: usize,
) -> String {
    let mut p = "Work only on the delegated task. Respect the permissions of the parent session."
        .to_string();
    if let Some(path) = workspace.filter(|s| !s.trim().is_empty()) {
        p.push_str(&format!("\nWorkspace path\n{path}\n{context}"));
    }
    p.push_str("\nReport changes, evidence and unresolved issues to the parent.");
    if role == "orchestrator" && depth < max_depth {
        p.push_str(&format!(
            "\nDelegation depth {depth} of {max_depth}. Children at the limit cannot delegate."
        ));
    }
    p
}
pub fn describe_subagent_failure(error: &str, scrub: &Scrub<'_>) -> String {
    let cleaned = redact_child_text(error, scrub);
    let mut lines = cleaned.lines().map(str::trim).filter(|s| !s.is_empty());
    let first = lines.next().unwrap_or("");
    let line = if first.starts_with("Traceback") {
        lines.next_back().unwrap_or(first)
    } else {
        first
    };
    if line.chars().count() > 200 {
        format!("{}...", line.chars().take(197).collect::<String>())
    } else {
        line.into()
    }
}
pub fn format_subagent_failure_line(
    status: &str,
    error: &str,
    seconds: f64,
    scrub: &Scrub<'_>,
) -> String {
    let reason = describe_subagent_failure(error, scrub);
    let elapsed = if seconds >= 120.0 {
        format!(" after {:.0} min", seconds / 60.0)
    } else if seconds > 0.0 {
        format!(" after {seconds:.0}s")
    } else {
        String::new()
    };
    let action = if status == "timeout" {
        "timed out"
    } else {
        "failed"
    };
    format!("Subagent {action}{elapsed}. {reason}")
        .trim()
        .into()
}
#[derive(Default)]
pub struct BatchOrdinals(HashMap<String, usize>);
impl BatchOrdinals {
    pub fn format_batch_tag(&mut self, delegation: &str) -> String {
        if delegation.is_empty() {
            return String::new();
        }
        let next = self.0.len() + 1;
        format!(
            "set {}",
            self.0.entry(delegation.to_string()).or_insert(next)
        )
    }
}
#[derive(Clone, Copy, Default)]
pub struct Visibility {
    pub status: bool,
    pub text: bool,
    pub tools: bool,
}
pub struct ChildProgressRelay {
    identity: Value,
    visibility: Visibility,
    pending: Vec<String>,
    tool_count: usize,
    finished: bool,
}
impl ChildProgressRelay {
    pub fn new(identity: &Value, visibility: Visibility, scrub: &Scrub<'_>) -> Self {
        let mut meta = json!({});
        for key in [
            "task_index",
            "task_count",
            "subagent_id",
            "parent_id",
            "child_session_id",
            "delegation_id",
            "depth",
        ] {
            if let Some(v) = identity.get(key).filter(|x| x.is_number() || x.is_string()) {
                meta[key] = redact_child_value(v, scrub);
            }
        }
        Self {
            identity: meta,
            visibility,
            pending: vec![],
            tool_count: 0,
            finished: false,
        }
    }
    fn event(&self, k: &str) -> Value {
        let mut e = self.identity.clone();
        e["type"] = json!(k);
        e["tool_count"] = json!(self.tool_count);
        e
    }
    pub fn flush(&mut self) -> Option<Value> {
        if self.pending.is_empty() {
            return None;
        }
        let mut e = self.event("subagent.progress");
        e["preview"] = json!(self.pending.join(", "));
        self.pending.clear();
        Some(e)
    }
    pub fn observe(&mut self, input: &Value, scrub: &Scrub<'_>) -> Vec<Value> {
        let mut out = vec![];
        if self.finished || !self.visibility.status {
            return out;
        }
        let Some(kind) = normalize_event(input["type"].as_str().unwrap_or("")) else {
            return out;
        };
        if matches!(kind, "subagent.tool_completed" | "subagent.thinking") {
            return out;
        }
        if kind == "subagent.tool" {
            self.tool_count = self.tool_count.saturating_add(1);
            if !self.visibility.tools {
                return out;
            }
            let name: String =
                redact_child_text(input["tool_name"].as_str().unwrap_or("tool"), scrub)
                    .chars()
                    .take(128)
                    .collect();
            let mut e = self.event(kind);
            e["tool_name"] = json!(name);
            out.push(e);
            self.pending.push(name);
            if self.pending.len() >= 5 {
                out.extend(self.flush());
            }
            return out;
        }
        if kind == "subagent.complete" {
            out.extend(self.flush());
            self.finished = true;
        }
        if kind == "subagent.text" || (!self.visibility.text && kind == "subagent.progress") {
            return out;
        }
        let mut e = self.event(kind);
        if self.visibility.text {
            if let Some(v) = input["preview"].as_str() {
                e["preview"] = json!(redact_child_text(v, scrub));
            }
        }
        if kind == "subagent.complete" {
            e["status"] = json!(match input["status"].as_str() {
                Some(
                    s @ ("completed" | "failed" | "error" | "timeout" | "cancelled" | "success"
                    | "ok"),
                ) => s,
                _ => "unknown",
            });
            e["duration_seconds"] = json!(input["duration_seconds"].as_f64().filter(|n| *n >= 0.0));
        }
        out.push(e);
        out
    }
}

crate::native::records::labels! {
    pub enum DelegateEvent {
        TaskProgress => "delegate.task_progress",
        TaskThinking => "delegate.task_thinking",
        TaskToolStarted => "delegate.tool_started",
        TaskToolCompleted => "delegate.tool_completed",
    }
}

crate::native::inputs::fields! {
    Kwargs {
        duration_seconds,
        failure_reason,
        status,
        summary,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    EventRecord {
        goal || "",
        stall_quiet_seconds ["_stall_quiet_seconds"] || 0,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    FunctionArgs {
        action || "",
        goal || "",
        tasks,
    }
    SessionRef {
        delegation_id,
        parent_scope ["_parent_scope"],
    }
}

crate::native::inputs::assign! {
    Kw {
        set_tool_count ["tool_count"],
        set_toolsets ["toolsets"],
    }
    Rec {
        set_last_tool ["last_tool"],
        set_tool_count ["tool_count"],
    }
    SessionRef {
        set_parent_scope ["_parent_scope"],
    }
}

crate::native::inputs::normalized! {
    FunctionArgs {
        action_strip_lower ["action"] trim_lower true true => "",
    }
}
