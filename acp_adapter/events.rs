//! ACP plan and message boundaries.
use serde_json::{json, Value};
pub fn build_plan_update_from_todo_result(result: &str) -> Option<Value> {
    let data: Value = serde_json::from_str(result).ok()?;
    let mut entries = Vec::new();
    for item in data["todos"].as_array()? {
        let raw = item["content"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| item["id"].as_str().unwrap_or(""))
            .trim();
        if raw.is_empty() {
            continue;
        }
        let mut content = raw.to_owned();
        let status = match item["status"].as_str().unwrap_or("").trim() {
            "completed" => "completed",
            "cancelled" => {
                content = format!("[cancelled] {raw}");
                "completed"
            }
            "in_progress" => "in_progress",
            _ => "pending",
        };
        entries.push(json!({"content":content,"priority":"medium","status":status}));
    }
    Some(json!({"sessionUpdate":"plan","entries":entries}))
}
#[derive(Default)]
pub struct AssistantMessageIdAllocator {
    active: Option<String>,
}
impl AssistantMessageIdAllocator {
    pub fn current(&mut self, fresh: impl FnOnce() -> String) -> &str {
        self.active.get_or_insert_with(fresh).as_str()
    }
    pub fn close(&mut self) {
        self.active = None;
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        todos,
    }
    Item {
        content,
        id || "",
        status || "pending",
    }
}

crate::native::inputs::required! {
    Data {
        todos,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Item {
        content_or_id ["content", "id"],
    }
}

crate::native::inputs::normalized! {
    Item {
        id_strip ["id"] trim false true => "",
        status_strip ["status"] trim true true => "pending",
    }
}
