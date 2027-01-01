//! One queue per conversation. Producers may enqueue while a turn runs.
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
#[derive(Default, Clone)]
pub struct Notices(Arc<Mutex<Vec<(String, String)>>>);
impl Notices {
    pub fn queue(&self, plugin: &str, text: &str) {
        if plugin.is_empty() || text.trim().is_empty() {
            return;
        }
        let mut queue = self.0.lock().unwrap_or_else(|e| e.into_inner());
        queue.retain(|(key, _)| key != plugin);
        let masked = super::redact::diagnostic(text);
        queue.push((
            plugin.to_string(),
            crate::utils::text::sanitize_display_text(&masked)
                .chars()
                .take(4096)
                .collect(),
        ));
        if queue.len() > 64 {
            queue.remove(0);
        }
    }
    pub fn attach(&self, row: &mut Value) -> bool {
        if !matches!(row["role"].as_str(), Some("user" | "tool"))
            || !(row["content"].is_array() || row["content"].is_string())
        {
            return false;
        }
        let notes = std::mem::take(&mut *self.0.lock().unwrap_or_else(|e| e.into_inner()));
        if notes.is_empty() {
            return false;
        }
        let text = notes
            .into_iter()
            .map(|(_, note)| note)
            .collect::<Vec<_>>()
            .join("\n\n");
        if let Some(parts) = row["content"].as_array_mut() {
            parts.push(json!({"type":"text","text":text}));
        } else {
            row["content"] =
                format!("{}\n\n{text}", row["content"].as_str().unwrap_or_default()).into()
        }
        true
    }
}

crate::native::inputs::fields! {
    Message {
        content,
        tool_call_id,
    }
}

crate::native::inputs::assign! {
    Message {
        set_content ["content"],
    }
}
