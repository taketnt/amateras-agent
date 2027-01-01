//! Admission and bounded scheduling for explicitly requested one-shot work.
//! A ticket carries public model identity only. No provider is contacted.
use super::{
    session_busy_controls::authorize,
    session_controls::{denied, fields, invalid, AuthorityConnection, ControlResult},
};
use crate::persistence::core::errors::AuthorityRefusal;
use serde_json::{json, Value};
use std::collections::{HashSet, VecDeque};

pub const WORKERS: usize = 4;
pub const ADMITTED: usize = 16;
pub fn validate(params: &Value, templates: &[&str]) -> ControlResult<()> {
    fields(
        params,
        &[
            "session_id",
            "profile",
            "template",
            "instructions",
            "input",
            "variables",
            "task",
            "temperature",
            "max_tokens",
        ],
    )?;
    for key in [
        "session_id",
        "profile",
        "template",
        "instructions",
        "input",
        "task",
    ] {
        if !params[key].is_null() && !params[key].is_string() {
            return Err(invalid());
        }
    }
    for key in ["temperature", "max_tokens"] {
        if !params[key].is_null() && !params[key].is_number() {
            return Err(invalid());
        }
    }
    if !params["variables"].is_null() && !params["variables"].is_object() {
        return Err(invalid());
    }
    let template = params["template"].as_str().unwrap_or("").trim();
    if (!template.is_empty() && !templates.contains(&template))
        || (template.is_empty()
            && ["instructions", "input"]
                .iter()
                .all(|k| params[*k].as_str().unwrap_or("").trim().is_empty()))
    {
        return Err(invalid());
    }
    Ok(())
}

pub struct Ticket {
    pub id: u64,
    pub profile: String,
    pub subject: String,
    pub request: Value,
}
#[derive(Default)]
pub struct Pool {
    queued: VecDeque<Ticket>,
    running: HashSet<u64>,
    next: u64,
    stopped: bool,
}
impl Pool {
    pub fn oneshot(
        &mut self,
        c: &AuthorityConnection,
        params: &Value,
        templates: &[&str],
        primary: impl FnOnce(&str) -> Option<(String, String)>,
        approved: impl FnOnce(&Value) -> bool,
    ) -> ControlResult<u64> {
        validate(params, templates)?;
        if self.stopped || c.draining {
            return Err(AuthorityRefusal::new("runtime_draining"));
        }
        c.authorize("session:read", params)?;
        let mut request = params.clone();
        if params["session_id"].as_str().is_some_and(|v| !v.is_empty()) {
            let sid = authorize(c, params, false)?;
            let (provider, model) =
                primary(sid).ok_or_else(|| AuthorityRefusal::new("model_unavailable"))?;
            if provider.trim().is_empty() || model.trim().is_empty() {
                return Err(invalid());
            }
            request["main_runtime"] = json!({"provider":provider,"model":model});
        }
        for k in ["template", "instructions", "input", "task"] {
            if request[k].is_null() {
                request[k] = json!("");
            }
        }
        for k in ["task", "template"] {
            request[k] = json!(request[k].as_str().unwrap_or("").trim());
        }
        if request["task"] == "" {
            request["task"] = json!("title_generation");
        }
        if request["variables"].is_null() {
            request["variables"] = json!({});
        }
        if request["temperature"].is_null() {
            request["temperature"] = json!(0.3);
        }
        let tokens = request["max_tokens"].as_f64().unwrap_or_default();
        if tokens < 0.0 || tokens > i32::MAX as f64 {
            return Err(invalid());
        }
        request["max_tokens"] = json!(if tokens == 0.0 { 1024 } else { tokens as i32 });
        if self.running.len() + self.queued.len() >= ADMITTED {
            return Err(AuthorityRefusal::new("busy"));
        }
        if !approved(&request) {
            return Err(denied());
        }
        self.next = self.next.checked_add(1).ok_or_else(invalid)?;
        self.queued.push_back(Ticket {
            id: self.next,
            profile: c.profile().into(),
            subject: c.subject().into(),
            request,
        });
        Ok(self.next)
    }
    pub fn take(&mut self, still_allowed: impl Fn(&Ticket) -> bool) -> Option<Ticket> {
        if self.stopped || self.running.len() >= WORKERS {
            return None;
        }
        while let Some(ticket) = self.queued.pop_front() {
            if still_allowed(&ticket) {
                self.running.insert(ticket.id);
                return Some(ticket);
            }
        }
        None
    }
    pub fn finish(&mut self, id: u64) -> bool {
        self.running.remove(&id)
    }
    pub fn forget(&mut self, profile: &str, subject: &str) {
        self.queued
            .retain(|t| t.profile != profile || t.subject != subject);
    }
    pub fn stop(&mut self) {
        self.stopped = true;
        self.queued.clear();
    }
}

crate::native::inputs::fields! {
    Params {
        input || "",
        instructions || "",
        max_tokens || 1024,
        profile,
        task || "",
        temperature,
        template || "",
        variables || {},
    }
}

crate::native::inputs::required! {
    Params {
        profile,
        temperature,
    }
}

crate::native::inputs::checks! {
    Params {
        has_profile ["profile"] truthy,
    }
}

crate::native::inputs::normalized! {
    Params {
        input_strip ["input"] trim false true => "",
        instructions_strip ["instructions"] trim false true => "",
        task_strip ["task"] trim false true => "",
        template_strip ["template"] trim false true => "",
    }
}
