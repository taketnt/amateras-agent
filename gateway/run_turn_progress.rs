//! Progress frames are validated and bounded before publication by the host.
use super::{
    delivery_ledger::{flood_wait_seconds, is_flood_error},
    session_tool_events::{bounded_args, bounded_result},
};
use serde_json::{json, Value};
use std::collections::VecDeque;

pub const OWED_SEND_ATTEMPTS: u8 = 5;
pub fn append_progress_repeat_count(message: &str, n: usize) -> String {
    let body = message.trim_end_matches(['\r', '\n']);
    if body.rsplit('\n').next().is_some_and(|l| l.trim() == "```") {
        let end = if message.ends_with("\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        return format!("{body}{end}(×{n})");
    }
    format!("{message} (×{n})")
}

fn compact(text: &str, max: usize) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() <= max {
        return text;
    }
    let prefix: String = text.chars().take(max.saturating_sub(3)).collect();
    format!("{}...", prefix.trim_end())
}
pub fn worker_tool_event(
    frame: &Value,
    generation: u64,
    current: u64,
    preview: impl FnOnce(&str, &Value) -> String,
    redact: impl Fn(&Value) -> Value,
) -> Option<Value> {
    if generation != current {
        return None;
    }
    let kind = frame["type"].as_str()?;
    let complete = match kind {
        "tool.start" => false,
        "tool.complete" => true,
        _ => return None,
    };
    if frame.as_object()?.len() != (if complete { 6 } else { 4 }) || !frame["args"].is_object() {
        return None;
    }
    let name = frame["name"].as_str()?;
    let id = frame["tool_call_id"].as_str()?;
    let args = redact(&frame["args"]);
    let mut payload = json!({"tool_id":id,"tool_call_id":id,"name":name,"tool_name":name,
        "context":compact(&preview(name,&args),80),"args":bounded_args(&args)});
    if complete {
        frame["result"].as_str()?;
        let error = frame["is_error"].as_bool()?;
        payload["is_error"] = json!(error);
        payload["result"] = json!(bounded_result(&redact(&frame["result"]), error));
    }
    Some(json!({"type":kind,"generation":generation,"payload":payload}))
}

#[derive(Default)]
pub struct TaskCard {
    tasks: Vec<Value>,
    anonymous: u64,
    pub native_failed: bool,
    pub suppressed: bool,
    pub fallback_id: Option<String>,
}
impl TaskCard {
    pub fn apply_event(&mut self, event: &Value) -> bool {
        let start = match event["type"].as_str() {
            Some("tool.started") => true,
            Some("tool.completed") => false,
            _ => return false,
        };
        let id = event["tool_call_id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| {
                self.anonymous += 1;
                format!("anonymous_{}", self.anonymous)
            });
        let name = event["tool_name"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or("tool");
        let preview = compact(event["preview"].as_str().unwrap_or(""), 64);
        let title = if start && !preview.is_empty() {
            format!("{name} - {preview}")
        } else {
            name.to_owned()
        };
        let pos = self
            .tasks
            .iter()
            .position(|t| t["id"] == id.as_str())
            .unwrap_or_else(|| {
                self.tasks
                    .push(json!({"id":id,"title":compact(&title,120)}));
                self.tasks.len() - 1
            });
        if start {
            self.tasks[pos]["title"] = json!(compact(&title, 120));
        }
        self.tasks[pos]["status"] = json!(if start {
            "in_progress"
        } else if event["is_error"] == true {
            "error"
        } else {
            "complete"
        });
        true
    }
    pub fn visible(&self) -> &[Value] {
        &self.tasks[self.tasks.len().saturating_sub(8)..]
    }
    pub fn fallback(&self) -> Option<String> {
        if self.suppressed {
            return None;
        }
        Some(
            self.visible()
                .iter()
                .map(|t| {
                    format!(
                        "{} ({})",
                        t["title"].as_str().unwrap_or_default(),
                        t["status"].as_str().unwrap_or_default()
                    )
                })
                .collect::<Vec<_>>()
                .join("\n"),
        )
    }
}

pub fn split_groups(lines: &[String], raw_limit: usize) -> Vec<String> {
    let max = if raw_limit > 128 {
        raw_limit - 64
    } else {
        raw_limit.max(1)
    };
    let mut groups = Vec::new();
    let mut current = String::new();
    let mut size = 0;
    for line in lines {
        let length = line.chars().count();
        if size > 0 && size + 1 + length > max {
            groups.push(std::mem::take(&mut current));
            size = 0;
        }
        if size > 0 {
            current.push('\n');
            size += 1;
        }
        for c in line.chars() {
            if size == max {
                groups.push(std::mem::take(&mut current));
                size = 0;
            }
            current.push(c);
            size += 1;
        }
    }
    if !current.is_empty() {
        groups.push(current);
    }
    groups
}
#[derive(Clone, Debug)]
pub struct Publication {
    pub edit_id: Option<String>,
    pub text: String,
}
#[derive(Default)]
pub struct Progress {
    lines: Vec<String>,
    last: Option<String>,
    repeats: usize,
    owed: VecDeque<Publication>,
    inflight: Option<Publication>,
    failures: u8,
    pub flood_until: f64,
    pub message_id: Option<String>,
    pub cleanup_ids: Vec<String>,
}
impl Progress {
    pub fn emit(&mut self, text: &str) {
        if self.last.as_deref() == Some(text) && !self.lines.is_empty() {
            self.repeats += 1;
            *self.lines.last_mut().unwrap() = append_progress_repeat_count(text, self.repeats);
        } else {
            self.last = Some(text.into());
            self.repeats = 1;
            self.lines.push(text.into());
        }
    }
    pub fn flush(&mut self, raw_limit: usize, reset: bool) {
        let mut editable = self.message_id.take();
        for text in split_groups(&self.lines, raw_limit) {
            self.owed.push_back(Publication {
                edit_id: editable.take(),
                text,
            });
        }
        if reset {
            self.lines.clear();
            self.last = None;
            self.repeats = 0;
        } else if let Some(last) = self.owed.back() {
            self.lines = vec![last.text.clone()];
        }
    }
    pub fn next(&mut self, now: f64) -> Option<Publication> {
        if now < self.flood_until || self.inflight.is_some() {
            return None;
        }
        self.inflight = self.owed.pop_front();
        self.inflight.clone()
    }
    /// Acknowledged prefixes are never retried. Only the undispatched chunks remain owed.
    pub fn settle(&mut self, result: &Value, now: f64) -> bool {
        let Some(item) = self.inflight.take() else {
            return false;
        };
        if result["success"] == true {
            self.failures = 0;
            if let Some(id) = result["message_id"].as_str().filter(|s| !s.is_empty()) {
                if !self.cleanup_ids.iter().any(|k| k == id) {
                    self.cleanup_ids.push(id.into());
                }
                if self.owed.is_empty() && !self.lines.is_empty() {
                    self.message_id = Some(id.into());
                }
            }
            return true;
        }
        let error = result["error"].as_str().unwrap_or("");
        let lower = error.to_ascii_lowercase();
        let flood =
            is_flood_error(error) || lower.contains("flood") || lower.contains("retry after");
        if flood {
            let delay = result["retry_after"]
                .as_f64()
                .filter(|n| *n > 0. && n.is_finite())
                .unwrap_or_else(|| {
                    if lower.chars().any(|c| c.is_ascii_digit()) {
                        flood_wait_seconds(error)
                    } else {
                        30.
                    }
                });
            self.flood_until = now + delay;
        }
        let raw = &result["raw_response"];
        let partial = raw["delivered_prefix"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
            || raw["delivered_message_ids"]
                .as_array()
                .is_some_and(|ids| !ids.is_empty())
            || result["continuation_message_ids"]
                .as_array()
                .is_some_and(|ids| !ids.is_empty());
        self.failures = self.failures.saturating_add(1);
        if self.failures >= OWED_SEND_ATTEMPTS {
            self.failures = 0;
            return false;
        }
        if let Some(chunks) = raw["undelivered_chunks"]
            .as_array()
            .filter(|a| !a.is_empty())
        {
            for text in chunks.iter().rev().filter_map(Value::as_str) {
                self.owed.push_front(Publication {
                    edit_id: None,
                    text: text.into(),
                });
            }
        } else if !partial && (flood || item.edit_id.is_some() || raw["ambiguous"] != true) {
            self.owed.push_front(item);
        }
        false
    }
}

crate::hermes_cli::config::readers! {
    Cfg {
        display_tool_progress_command ["display", "tool_progress_command"],
    }
}

crate::native::inputs::fields! {
    Args {
        command,
    }
    Kwargs {
        duration || 0,
        duration_seconds,
        failure_reason,
        goal,
        status,
        summary,
    }
    Payload {
        revision => 0,
        todos,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Frame {
        result,
        type_field ["type"],
    }
    Raw {
        ambiguous,
        delivered_message_ids,
        delivered_prefix,
        is_error,
        preview,
        tool_call_id || "",
        tool_name || "tool",
        type_field ["type"],
        undelivered_chunks,
    }
}

crate::native::inputs::required! {
    Args {
        command,
    }
    Frame {
        args,
        is_error,
        name,
        result,
        tool_call_id,
    }
    Payload {
        todos,
    }
    Task {
        status,
        title,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Raw {
        delivered_message_ids_or_delivered_prefix ["delivered_message_ids", "delivered_prefix"],
    }
}

crate::native::inputs::assign! {
    Kwargs {
        set_finalize ["finalize"] => true,
        set_metadata ["metadata"],
    }
    Payload {
        set_labels ["labels"],
        set_result_text ["result_text"],
    }
    Task {
        set_status ["status"],
    }
}

crate::native::inputs::checks! {
    Raw {
        has_undelivered_chunks ["undelivered_chunks"] truthy,
    }
}
