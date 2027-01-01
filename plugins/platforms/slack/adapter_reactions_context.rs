use serde_json::Value;
use std::{collections::HashSet, sync::mpsc::SyncSender};

pub const REACTION_MARKER_MAX: usize = 8;

pub fn slack_reactions_marker(message: &Value) -> String {
    let mut parts = Vec::new();
    let mut extra = 0;
    for reaction in message["reactions"].as_array().into_iter().flatten() {
        let Some(name) = reaction["name"].as_str() else {
            continue;
        };
        let safe: String = name
            .chars()
            .filter(|c| c.is_alphanumeric() || "_+'-:".contains(*c))
            .collect();
        let safe = safe.trim_matches(':');
        if safe.is_empty() {
            continue;
        }
        if parts.len() >= REACTION_MARKER_MAX {
            extra += 1;
            continue;
        }
        let count = reaction["count"].as_u64().unwrap_or_default();
        parts.push(if count > 1 {
            format!(":{safe}:×{count}")
        } else {
            format!(":{safe}:")
        });
    }
    if parts.is_empty() {
        return String::new();
    }
    if extra > 0 {
        parts.push(format!("+{extra} more"));
    }
    format!("[reactions: {}]", parts.join(" "))
}

pub struct EyesRetirement {
    pub team_id: String,
    pub channel: String,
    pub ts: String,
}

/// Best effort. A dropped turn must not block on a full queue or initiate network I/O.
pub fn abandon_eyes_reaction(queue: Option<&SyncSender<EyesRetirement>>, event: &Value) {
    let Some(queue) = queue else { return };
    let source = &event["source"];
    let channel = source["chat_id"].as_str().unwrap_or_default();
    let ts = event["message_id"].as_str().unwrap_or_default();
    if !channel.is_empty() && !ts.is_empty() {
        let _ = queue.try_send(EyesRetirement {
            team_id: source["scope_id"].as_str().unwrap_or_default().to_owned(),
            channel: channel.into(),
            ts: ts.into(),
        });
    }
}

impl EyesRetirement {
    /// The reaction owner schedules removal once, on its own event loop.
    pub fn retire(self, tracked: &mut HashSet<(String, String)>, remove: impl FnOnce(Self, &str)) {
        if tracked.remove(&(self.team_id.clone(), self.ts.clone())) {
            remove(self, "eyes");
        }
    }
}

crate::native::patterns::compiled!(UNSAFE_NAME_CHARS_PATTERN, r#"[^\w+'\-:]+"#);

crate::native::inputs::fields! {
    Msg {
        reactions,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Reaction {
        count,
        name || "",
    }
}
