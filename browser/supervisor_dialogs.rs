//! Dialog observation never authorizes a response.
use serde_json::{json, Value};
use std::collections::VecDeque;
pub const DEFAULT_DIALOG_TIMEOUT_S: u64 = 300;
pub const RECENT_DIALOGS_MAX: usize = 20;
#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub enum DialogPolicy {
    #[default]
    MustRespond,
    AutoDismiss,
    AutoAccept,
}
impl DialogPolicy {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "must_respond" => Some(Self::MustRespond),
            "auto_dismiss" => Some(Self::AutoDismiss),
            "auto_accept" => Some(Self::AutoAccept),
            _ => None,
        }
    }
}
struct Pending {
    session: String,
    view: Value,
    opened: u64,
}
#[derive(Default)]
pub struct Dialogs {
    seq: u64,
    pending: VecDeque<Pending>,
    recent: VecDeque<Value>,
}
impl Dialogs {
    pub fn open(
        &mut self,
        session: &str,
        p: &Value,
        now: u64,
        redact: impl Fn(&str) -> String,
    ) -> Option<String> {
        let kind = p["type"].as_str()?;
        if session.is_empty() || !matches!(kind, "alert" | "confirm" | "prompt" | "beforeunload") {
            return None;
        }
        self.seq = self.seq.checked_add(1)?;
        let id = format!("d-{}", self.seq);
        let view = json!({"id":id,"type":kind,"message":redact(p["message"].as_str().unwrap_or_default()),
            "default_prompt":"","opened_at":now,"frame_id":p["frameId"].as_str()});
        self.pending.push_back(Pending {
            session: session.into(),
            view,
            opened: now,
        });
        Some(id)
    }
    pub fn due(&self, now: u64, timeout: u64) -> Vec<&str> {
        self.pending
            .iter()
            .filter(|p| now >= p.opened.saturating_add(timeout))
            .filter_map(|p| p.view["id"].as_str())
            .collect()
    }
    pub fn session_of(&self, id: &str) -> Option<&str> {
        self.pending
            .iter()
            .find(|p| p.view["id"] == id)
            .map(|p| p.session.as_str())
    }
    pub fn retire(&mut self, id: &str, by: &str, now: u64) -> bool {
        if !matches!(by, "agent" | "auto_policy" | "remote" | "watchdog") {
            return false;
        }
        let Some(index) = self.pending.iter().position(|p| p.view["id"] == id) else {
            return false;
        };
        let Some(p) = self.pending.remove(index) else {
            return false;
        };
        let mut view = p.view;
        if let Some(row) = view.as_object_mut() {
            row.remove("default_prompt");
        }
        view["closed_at"] = json!(now);
        view["closed_by"] = json!(by);
        self.recent.push_back(view);
        if self.recent.len() > RECENT_DIALOGS_MAX * 2 {
            self.recent.drain(..self.recent.len() - RECENT_DIALOGS_MAX);
        }
        true
    }
    pub fn closed(&mut self, session: &str, now: u64) -> bool {
        let Some(p) = self.pending.iter().find(|p| p.session == session) else {
            return false;
        };
        let id = p.view["id"].as_str().unwrap_or_default().to_owned();
        self.retire(&id, "remote", now)
    }
    pub fn snapshot(&self) -> Value {
        let mut v =
            json!({"pending_dialogs":self.pending.iter().map(|p|&p.view).collect::<Vec<_>>()});
        if !self.recent.is_empty() {
            v["recent_dialogs"] = json!(self
                .recent
                .iter()
                .skip(self.recent.len().saturating_sub(RECENT_DIALOGS_MAX))
                .collect::<Vec<_>>());
        }
        v
    }
}

crate::native::inputs::fields! {
    Params {
        default_prompt ["defaultPrompt"] || "",
        frame_id ["frameId"],
        message || "",
        request => {},
        request_id ["requestId"],
        type_field ["type"] || "",
    }
}

crate::native::inputs::assign! {
    Params {
        set_prompt_text ["promptText"],
    }
}
