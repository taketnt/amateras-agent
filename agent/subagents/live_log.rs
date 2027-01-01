//! Redacted transcript records for a host-controlled append-only store.
use super::{
    progress::{normalize_event, Visibility},
    redaction::{redact_child_text, Scrub},
};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
pub const LIVE_RETENTION_DAYS: u64 = 7;
pub fn live_transcript_root(home: &Path) -> PathBuf {
    home.join("cache/delegation/live")
}
fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}
pub fn stale_live_dir(id: &str, modified: u64, now: u64) -> bool {
    valid_id(id) && now.saturating_sub(modified) > LIVE_RETENTION_DAYS * 86400
}
fn one_line(s: &str, n: usize, scrub: &Scrub<'_>) -> String {
    let text = redact_child_text(s, scrub)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let size = text.chars().count();
    if size <= n {
        return text;
    }
    format!(
        "{} …(+{} chars)",
        text.chars().take(n).collect::<String>(),
        size - n
    )
}
pub struct LiveTranscriptWriter {
    id: String,
    index: usize,
    access: Visibility,
    stream: String,
    withheld: bool,
    ended: bool,
}
impl LiveTranscriptWriter {
    pub fn new(id: &str, index: usize, access: Visibility) -> Option<Self> {
        (valid_id(id) && access.status).then(|| Self {
            id: id.into(),
            index,
            access,
            stream: String::new(),
            withheld: false,
            ended: false,
        })
    }
    pub fn relative_path(&self, can_show_paths: bool) -> Option<PathBuf> {
        can_show_paths.then(|| PathBuf::from(&self.id).join(format!("task-{}.log", self.index)))
    }
    pub fn flush_stream(&mut self, scrub: &Scrub<'_>) -> Option<Value> {
        if self.withheld {
            self.withheld = false;
            return Some(json!({"role":"assistant","text":"[oversized stream withheld]"}));
        }
        if self.stream.is_empty() {
            return None;
        }
        let text = one_line(&self.stream, 600, scrub);
        self.stream.clear();
        Some(json!({"role":"assistant","text":text}))
    }
    pub fn observe(&mut self, input: &Value, scrub: &Scrub<'_>) -> Vec<Value> {
        let mut records = Vec::new();
        if self.ended {
            return records;
        }
        let Some(k) = normalize_event(input["type"].as_str().unwrap_or("")) else {
            return records;
        };
        if k == "subagent.text" {
            if self.access.text && !self.withheld {
                let s = input["preview"].as_str().unwrap_or("");
                if self.stream.len().saturating_add(s.len()) > 65536 {
                    self.withheld = true;
                    self.stream.clear();
                } else {
                    self.stream.push_str(s);
                }
            }
            return records;
        }
        if k == "subagent.thinking" {
            return records;
        }
        records.extend(self.flush_stream(scrub));
        let mut row = json!({"role":k});
        match k {
            "subagent.tool" | "subagent.tool_completed" if self.access.tools => {
                row["tool"] = json!(one_line(
                    input["tool_name"].as_str().unwrap_or(""),
                    128,
                    scrub
                ));
                if self.access.text {
                    let key = if k == "subagent.tool" {
                        "preview"
                    } else {
                        "result"
                    };
                    row["text"] = json!(one_line(
                        input[key].as_str().unwrap_or(""),
                        if key == "preview" { 220 } else { 400 },
                        scrub
                    ));
                }
            }
            "subagent.complete" => {
                self.ended = true;
                row["status"] = json!(one_line(
                    input["status"].as_str().unwrap_or("unknown"),
                    32,
                    scrub
                ));
                if self.access.text {
                    row["text"] = json!(one_line(
                        input["summary"].as_str().unwrap_or(""),
                        400,
                        scrub
                    ));
                }
            }
            "subagent.start" | "subagent.spawn_requested" | "subagent.progress"
                if self.access.text =>
            {
                row["text"] = json!(one_line(
                    input["preview"].as_str().unwrap_or(""),
                    500,
                    scrub
                ));
            }
            _ => return records,
        }
        records.push(row);
        records
    }
}
pub fn create_manifest(
    id: &str,
    tasks: &[Value],
    started: u64,
    access: Visibility,
    scrub: &Scrub<'_>,
) -> Option<Value> {
    if !valid_id(id) || !access.status {
        return None;
    }
    let items: Vec<_> = tasks
        .iter()
        .enumerate()
        .map(|(i, t)| {
            json!({"index":i,"status":"running",
        "goal":access.text.then(||one_line(t["goal"].as_str().unwrap_or(""),500,scrub))})
        })
        .collect();
    Some(json!({"delegation_id":id,"task_count":tasks.len(),"started":started,"tasks":items}))
}
pub fn update_manifest_statuses(
    manifest: &mut Value,
    results: &[Value],
    completed: Option<u64>,
    scrub: &Scrub<'_>,
) {
    if let Some(tasks) = manifest["tasks"].as_array_mut() {
        for t in tasks {
            if let Some(r) = results.iter().find(|r| r["task_index"] == t["index"]) {
                if let Some(s) = r["status"].as_str() {
                    t["status"] = json!(one_line(s, 32, scrub));
                }
            }
        }
        if let Some(at) = completed {
            manifest["completed"] = json!(at);
        }
    }
}

crate::native::inputs::fields! {
    Kwargs {
        duration_seconds,
        summary,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        error,
        exit_reason,
    }
    Task {
        index,
        status,
    }
}

pub const ASSISTANT_MAX: usize = 600;
pub const THINKING_MAX: usize = 300;
pub const ARGS_MAX: usize = 220;
pub const RESULT_MAX: usize = 400;
pub const KICKOFF_MAX: usize = 500;
pub const STREAM_BUFFER_FLUSH_CHARS: usize = 4000;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Manifest {
        model,
        tasks => [],
    }
}

crate::native::inputs::required! {
    Entry {
        error,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Kw {
        duration,
        is_error,
        result,
    }
    Task {
        index_field ["index"],
    }
}

crate::native::inputs::assign! {
    Manifest {
        set_completed ["completed"],
        set_model ["model"],
    }
    Task {
        set_exit_reason ["exit_reason"],
        set_model ["model"],
        set_status ["status"],
    }
}

crate::native::inputs::checks! {
    Kw {
        has_is_error ["is_error"] truthy,
    }
    Manifest {
        has_model ["model"] truthy,
    }
}
