//! Per-session busy input policy and generation-fenced correction.
use super::session_controls::{fields, invalid, text, AuthorityConnection, ControlResult};
use crate::{approval::yolo::SessionFlags, persistence::core::errors::AuthorityRefusal};
use serde_json::{json, Value};
const VERBOSE: [&str; 4] = ["off", "new", "all", "verbose"];
pub fn authorize<'a>(c: &AuthorityConnection, p: &'a Value, write: bool) -> ControlResult<&'a str> {
    c.session(
        p,
        if write {
            "session:control"
        } else {
            "session:read"
        },
    )
}
fn switch(v: &Value) -> ControlResult<bool> {
    match v
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| v.to_string())
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "1" | "true" | "on" => Ok(true),
        "0" | "false" | "off" => Ok(false),
        _ => Err(invalid()),
    }
}
fn tier(value: &str) -> ControlResult<&'static str> {
    match value.trim().to_ascii_lowercase().as_str() {
        "" | "normal" | "default" | "standard" | "off" | "none" => Ok("normal"),
        "fast" | "priority" | "on" => Ok("priority"),
        "ultrafast" | "ultra" => Ok("ultrafast"),
        "auto" => Ok("auto"),
        "cold" => Ok("cold"),
        _ => Err(invalid()),
    }
}
pub struct BusyConfig {
    session_id: String,
    route: String,
    busy: String,
    verbose: usize,
    show_reasoning: bool,
    pub service_tier: String,
}
impl BusyConfig {
    pub fn new(sid: &str, route: &str, source: &str, mode: &str, show_reasoning: bool) -> Self {
        let mode = match mode {
            "interrupt" | "steer" | "queue" => mode,
            _ if source == "tui" => "queue",
            _ => "interrupt",
        };
        Self {
            session_id: sid.into(),
            route: route.into(),
            busy: mode.into(),
            verbose: 2,
            show_reasoning,
            service_tier: "normal".into(),
        }
    }
    /// The session flag is only a display preference and grants no permissions.
    pub fn busy_config(
        &mut self,
        c: &AuthorityConnection,
        p: &Value,
        write: bool,
        flags: &mut SessionFlags,
        persist_flag: impl FnOnce(bool) -> ControlResult<()>,
    ) -> ControlResult {
        let sid = authorize(c, p, write)?;
        if sid != self.session_id {
            return Err(invalid());
        }
        fields(p, &["session_id", "profile", "key", "value"])?;
        if !write && p.get("value").is_some() {
            return Err(invalid());
        }
        let key = text(&p["key"])?;
        let v = &p["value"];
        let value = match key {
            "model" if write => return Err(AuthorityRefusal::new("use_session_mutation_model")),
            "busy" => {
                if write {
                    let word = text(v)?;
                    if !matches!(word, "interrupt" | "steer" | "queue") {
                        return Err(invalid());
                    }
                    self.busy = word.to_owned();
                }
                self.busy.clone()
            }
            "verbose" => {
                if write {
                    let word = text(v)?;
                    self.verbose = if word == "cycle" {
                        (self.verbose + 1) % 4
                    } else {
                        VERBOSE
                            .iter()
                            .position(|s| *s == word)
                            .ok_or_else(invalid)?
                    }
                }
                VERBOSE[self.verbose].to_owned()
            }
            "show_reasoning" => {
                if write {
                    self.show_reasoning = switch(v)?
                }
                u8::from(self.show_reasoning).to_string()
            }
            "service_tier" if write => {
                self.service_tier = tier(v.as_str().ok_or_else(invalid)?)?.into();
                self.service_tier.clone()
            }
            "yolo" => {
                let enabled = if write {
                    let target = if v.is_null() { None } else { Some(switch(v)?) };
                    flags.toggle_session_yolo(&self.route, target, false, persist_flag)?
                } else {
                    flags.enabled(&self.route)
                };
                u8::from(enabled).to_string()
            }
            _ => return Err(invalid()),
        };
        Ok(json!({"key":key,"value":value,"scope":"session"}))
    }
}
pub fn adopts_owner_agent(source: &str, managed: bool) -> bool {
    !managed && source != "cron"
}
pub fn dismiss_job_suggestions(snapshot: &[Value], mut dismiss: impl FnMut(&str) -> bool) -> usize {
    snapshot
        .iter()
        .filter(|p| p["kind"] == "approval" && p["optional"] == true)
        .filter_map(|p| p["prompt_id"].as_str())
        .filter(|id| dismiss(id))
        .count()
}
pub fn resume_and_interrupt(
    stops: u64,
    current_stops: u64,
    kept: bool,
    draining: bool,
    expected: Option<&str>,
    running: Option<&str>,
) -> (bool, bool) {
    (
        !kept && stops == current_stops,
        !draining && expected.is_some_and(|id| !id.is_empty() && Some(id) == running),
    )
}
pub enum Delivery {
    Latched,
    Accepted(Option<String>),
    Rejected,
}
pub struct RunningTurn<'a> {
    pub sid: &'a str,
    pub epoch: i64,
    pub generation: i64,
    pub managed: bool,
    pub goal_active: bool,
}
/// The host resolves attachments to local notes and parses voice metadata
/// before invoking the receiver while holding its running-generation guard.
pub fn correct(
    c: &AuthorityConnection,
    turn: &RunningTurn<'_>,
    verb: &str,
    p: &Value,
    prepare: impl FnOnce(&Value) -> ControlResult<String>,
    receive: impl FnOnce(&str, i64, &str, &str, bool) -> ControlResult<Delivery>,
) -> ControlResult {
    let sid = authorize(c, p, true)?;
    fields(
        p,
        &[
            "session_id",
            "profile",
            "execution_generation",
            "text",
            "voice_aside",
            "attachments",
        ],
    )?;
    if !matches!(verb, "steer" | "redirect") || sid != turn.sid {
        return Err(invalid());
    }
    if p["execution_generation"].as_i64() != Some(turn.generation) || turn.generation <= 0 {
        return Err(AuthorityRefusal::new("stale_generation"));
    }
    if turn.managed {
        return Err(AuthorityRefusal::new("unsupported_control"));
    }
    let raw = p["text"].as_str().ok_or_else(invalid)?;
    if !p["attachments"].is_null() && (verb != "steer" || !p["attachments"].is_array()) {
        return Err(invalid());
    }
    if raw.trim().is_empty() && p["attachments"].as_array().is_none_or(Vec::is_empty) {
        return Err(invalid());
    }
    let content = prepare(p)?;
    if content.trim().is_empty() {
        return Err(invalid());
    }
    let yield_goal = verb == "steer" && turn.goal_active && p["voice_aside"].is_null();
    let mut result =
        json!({"text":raw,"execution_generation":turn.generation,"authority_epoch":turn.epoch});
    match receive(sid, turn.generation, verb, &content, yield_goal)? {
        Delivery::Rejected => {
            result["status"] = json!("rejected");
            result["delivered"] = json!(false)
        }
        Delivery::Latched => result["status"] = json!("queued"),
        Delivery::Accepted(ticket) => {
            result["status"] = json!(if verb == "steer" {
                "queued"
            } else {
                "redirected"
            });
            if let Some(id) = ticket {
                result["submission_id"] = json!(id)
            }
        }
    }
    Ok(result)
}

crate::native::inputs::fields! {
    Params {
        attachments,
        execution_generation,
        profile,
        text,
        value,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Display {
        busy_input_mode,
    }
}

crate::native::inputs::required! {
    Committed {
        media,
        media_types,
    }
    Execution {
        execution_generation,
    }
    Named {
        submission,
    }
    Params {
        execution_generation,
        profile,
        text,
        value,
    }
    Reference {
        path,
    }
    Result {
        status,
    }
    Row {
        status,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Execution {
        admission_id,
    }
    Params {
        key,
    }
}

crate::native::inputs::checks! {
    Params {
        key_is_model ["key"] eq => "model",
        key_is_not_busy ["key"] ne => "busy",
        key_is_service_tier ["key"] eq => "service_tier",
        key_is_show_reasoning ["key"] eq => "show_reasoning",
        key_is_verbose ["key"] eq => "verbose",
        key_is_yolo ["key"] eq => "yolo",
        profile_is_not_null ["profile"] ne => null,
    }
}
