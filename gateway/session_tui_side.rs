//! User-requested side work. No implicit model resolution, execution or credential forwarding.
use super::{
    session_controls::{denied, fields, invalid, text, AuthorityConnection, ControlResult},
    session_runtime_workers::{RuntimeWorkers, Token, Work},
};
use crate::persistence::core::errors::AuthorityRefusal;
use serde_json::{json, Value};
pub struct SideTask {
    token: Token,
    profile: String,
    subject: String,
    session_id: String,
    generation: u64,
    event: &'static str,
    request: Value,
    abandoned: bool,
}
pub fn admit(
    c: &AuthorityConnection,
    p: &Value,
    method: &str,
    generation: u64,
    runtime: &RuntimeWorkers,
    prepare: impl FnOnce(&str, &str, &Value) -> ControlResult<(String, Vec<String>)>,
    approved: impl FnOnce(&str, &str, &Value) -> bool,
) -> ControlResult<SideTask> {
    let (prefix, event, key) = match method {
        "prompt.background" => ("bg", "background.complete", "text"),
        "prompt.btw" => ("btw", "btw.complete", "text"),
        "preview.restart" => ("preview", "preview.restart.complete", "url"),
        _ => return Err(invalid()),
    };
    let sid = c.session(p, "session:submit")?;
    let value = text(&p[key])?;
    let mut request = if key == "url" {
        fields(p, &["session_id", "profile", "url", "cwd", "context"])?;
        for field in ["context", "cwd"] {
            if !p[field].is_null() && !p[field].is_string() {
                return Err(invalid());
            }
        }
        if value.contains(['@', '?', '#']) || value.contains(char::is_control) {
            return Err(invalid());
        }
        json!({"url":value,"cwd":p["cwd"],"context":p["context"]})
    } else {
        fields(p, &["session_id", "profile", "text", "attachments"])?;
        if !p["attachments"].is_null() && !p["attachments"].is_array() {
            return Err(invalid());
        }
        let (expanded, files) = prepare(sid, value, &p["attachments"])?;
        json!({"text":expanded,"attachments":files})
    };
    request["method"] = json!(method);
    if !approved(c.profile(), sid, &request) {
        return Err(denied());
    }
    let token = runtime
        .track(Work::SideAgent(sid.into()))
        .map_err(|_| AuthorityRefusal::new("runtime_draining"))?;
    request["task_id"] = json!(format!("{prefix}_{:06x}", token.id()));
    Ok(SideTask {
        token,
        session_id: sid.into(),
        profile: c.profile().into(),
        subject: c.subject().into(),
        event,
        generation,
        request,
        abandoned: false,
    })
}
impl SideTask {
    pub fn request(&self) -> &Value {
        &self.request
    }
    pub fn cancel(&mut self) {
        self.abandoned = true;
    }
    pub fn work_id(&self) -> u64 {
        self.token.id()
    }
    pub fn finish(
        self,
        c: &AuthorityConnection,
        generation: u64,
        public_text: &str,
    ) -> ControlResult<Option<Value>> {
        if self.abandoned || self.generation != generation {
            return Ok(None);
        }
        if self.profile != c.profile() || self.subject != c.subject() {
            return Err(denied());
        }
        c.session(&json!({"session_id":self.session_id}), "session:submit")?;
        let mut payload = json!({"task_id":self.request["task_id"],"text":public_text});
        if self.event == "btw.complete" {
            payload["question"] = self.request["text"].clone();
        }
        Ok(Some(
            json!({"session_id":self.session_id,"event_type":self.event,"payload":payload}),
        ))
    }
}
