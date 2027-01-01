//! Projection of host-provided public progress events for an attached local viewer.
use super::{
    display_config::local_display_config,
    session_tool_events::{bounded_args, bounded_result},
};
use serde_json::{json, Value};
use std::{collections::HashMap, time::Instant};

pub fn show_reasoning(live: Option<&Value>, source: &str, display: &Value) -> bool {
    let Some(live) = live else {
        return false;
    };
    if !live["show_reasoning"].is_null() {
        return live["show_reasoning"] == true;
    }
    matches!(source, "tui" | "gui")
        && local_display_config(display)["show_reasoning"]
            .as_bool()
            .unwrap_or(true)
}
pub fn prompt_timeout_s(local: bool, kind: &str, approval: i64, clarify: i64) -> Option<u64> {
    let n = if kind == "approval" {
        approval
    } else {
        clarify
    };
    (local && n > 0).then_some(n as u64)
}
pub struct DisplayOptions {
    pub current: bool,
    pub show_summary: bool,
    pub classic: bool,
}
pub fn publish_progress(
    event: &str,
    name: &str,
    public_preview: &str,
    meta: &Value,
    DisplayOptions {
        current,
        show_summary,
        classic,
    }: DisplayOptions,
    descendant: impl Fn(&str) -> bool,
) -> Option<Value> {
    if event == "subagent.text" {
        return None;
    }
    let sub = event.starts_with("subagent.");
    if !current {
        if !sub {
            return None;
        }
        let id = meta["subagent_id"].as_str().filter(|s| !s.is_empty())?;
        if !(descendant(id)
            || event == "subagent.spawn_requested"
                && meta["parent_id"].as_str().is_some_and(descendant))
        {
            return None;
        }
    }
    let preview = bounded_result(&json!(public_preview), false);
    let mut payload = json!({});
    if sub || event == "tool.progress" {
        payload = json!({"name":name,"preview":preview});
        for k in [
            "subagent_id",
            "parent_id",
            "task_index",
            "call_id",
            "status",
            "depth",
            "tool_count",
        ] {
            if !meta[k].is_null() {
                payload[k] = meta[k].clone();
            }
        }
    } else {
        if !show_summary && (!classic || event == "reasoning.available") {
            return None;
        }
        match event {
            "reasoning.available" => payload = json!({"text":preview}),
            "moa.reference" => payload = json!({"label":name,"text":preview}),
            "moa.progress" => payload = json!({"label":name}),
            "moa.aggregating" | "moa.phase" => {
                if !name.is_empty() || event == "moa.aggregating" {
                    payload["aggregator"] = json!(name);
                }
            }
            _ => return None,
        }
        for (from, to) in [
            ("moa_index", "index"),
            ("moa_count", "count"),
            ("moa_refs_done", "refs_done"),
            ("moa_refs_total", "refs_total"),
            ("moa_phase", "phase"),
        ] {
            if !meta[from].is_null() {
                payload[to] = meta[from].clone();
            }
        }
        if event == "moa.progress"
            && (payload["refs_done"].is_null() || payload["refs_total"].is_null())
        {
            return None;
        }
        if event == "moa.phase" && payload["phase"].as_str().unwrap_or("").is_empty() {
            return None;
        }
    }
    Some(json!({"event_type":event,"payload":bounded_args(&payload),"execution_scoped":current}))
}
#[derive(Default)]
pub struct ViewerEvents {
    starts: HashMap<String, Instant>,
    diffs: HashMap<String, String>,
}
impl ViewerEvents {
    pub fn note_tool_start(&mut self, id: &str, now: Instant) {
        self.starts.insert(id.into(), now);
        self.diffs.remove(id);
    }
    pub fn stored_result_metadata(
        &mut self,
        id: &str,
        result: &Value,
        rendered: Option<String>,
    ) -> Value {
        let Some(diff) = rendered.filter(|d| !d.is_empty()) else {
            return json!({});
        };
        let diff = bounded_result(&json!(diff), false);
        self.diffs.insert(id.into(), diff.clone());
        let parsed = result
            .as_str()
            .and_then(|s| serde_json::from_str::<Value>(s).ok());
        if !parsed.as_ref().unwrap_or(result)["diff"].is_null() {
            return json!({});
        }
        json!({"tool_result_metadata":{"inline_diff":diff}})
    }
    pub fn complete_fields(&mut self, id: &str, now: Instant, tool: &str, result: &Value) -> Value {
        let duration = self
            .starts
            .remove(id)
            .map(|s| now.saturating_duration_since(s).as_secs_f64());
        let mut data = json!({"duration_s":duration,"inline_diff":self.diffs.remove(id)});
        if matches!(tool, "todo" | "todo_write" | "todowrite") {
            let parsed = result
                .as_str()
                .and_then(|s| serde_json::from_str::<Value>(s).ok());
            let value = parsed.as_ref().unwrap_or(result);
            if value["todos"].is_array() {
                data["todos"] = bounded_args(&value["todos"]);
            }
        }
        data
    }
}

crate::native::inputs::fields! {
    Kwargs {
        sep => " ",
    }
    Payload {
        parent_id,
        phase,
        subagent_id,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        diff,
    }
    Record {
        agent,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Display {
        show_reasoning => true,
    }
}

crate::native::inputs::assign! {
    Fields {
        set_image_path ["image_path"],
        set_inline_diff ["inline_diff"],
    }
}
