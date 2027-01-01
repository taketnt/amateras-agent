//! Transport-independent ACP session ownership. The host supplies authenticated RPC and editor I/O.
use super::{
    entry,
    gateway_commands::{recognized, run_command, Plan},
    gateway_media::{stage_user_content, submit_fingerprint},
    gateway_reply::GatewayReply,
    gateway_session_meta::{current_mode, title_update, usage_update},
};
pub use crate::gateway::session_acp_lifecycle::{end_idle_acp_session, reopen_if_reattached};
use crate::gateway::{platforms::media_cache::Cache, session_controls::AuthorityConnection};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};

pub const EDITOR_MCP_RPC_TIMEOUT: u64 = 300;
pub fn initialize(protocol: u32) -> Value {
    json!({"protocolVersion":protocol,"agentInfo":{"name":"amateras-agent","version":entry::version()},
        "agentCapabilities":{"loadSession":true,"promptCapabilities":{"image":true},
        "sessionCapabilities":{"close":{},"resume":{}}},"authMethods":[]})
}
pub fn slash_command(text: &str) -> Option<(&str, &str)> {
    let raw = text.trim_start().strip_prefix('/')?;
    let (command, arg) = raw.split_once(char::is_whitespace).unwrap_or((raw, ""));
    recognized(command).then_some((command, arg.trim()))
}
#[derive(Default)]
struct Session {
    snapshot: Value,
    title: String,
    mode: String,
    unacked: Option<(String, Value)>,
    replies: HashMap<String, GatewayReply>,
    terminals: VecDeque<String>,
    generation: u64,
}
pub struct GatewayAcpAgent {
    authority: AuthorityConnection,
    sessions: HashMap<String, Session>,
}
impl GatewayAcpAgent {
    pub fn new(authority: AuthorityConnection) -> Self {
        Self {
            authority,
            sessions: HashMap::new(),
        }
    }
    pub fn adopt(
        &mut self,
        sid: &str,
        snapshot: Value,
        generation: u64,
        allow_open: bool,
        owner: impl FnOnce(&str, &str, &str) -> bool,
    ) -> Result<(), &'static str> {
        if !snapshot.is_object() || snapshot.get("session_id").is_some_and(|s| s != sid) {
            return Err("invalid_params");
        }
        if self
            .sessions
            .get(sid)
            .map_or(!allow_open, |s| s.generation > generation)
        {
            return Err("stale_generation");
        }
        self.authority
            .attach(sid, snapshot["cursor"].as_u64().unwrap_or_default(), owner)
            .map_err(|_| "permission_denied")?;
        let state = self.sessions.entry(sid.into()).or_default();
        state.generation = generation;
        state.mode = current_mode(&snapshot["info"]).into();
        state.snapshot = snapshot;
        Ok(())
    }
    pub fn command(&self, sid: &str, text: &str, receipt: &Value) -> Result<Plan, &'static str> {
        let state = self.sessions.get(sid).ok_or("not_found")?;
        let (name, arg) = slash_command(text).ok_or("unsupported_command")?;
        run_command(sid, name, arg, &state.snapshot, receipt)
    }
    pub fn prepare_submit(
        &mut self,
        sid: &str,
        input_id: &str,
        content: &Value,
        cache: &dyn Cache,
        max_image: usize,
        approved: impl FnOnce(&str, &Value) -> bool,
    ) -> Result<Value, &'static str> {
        self.authority
            .session(&json!({"session_id":sid}), "session:submit")
            .map_err(|_| "permission_denied")?;
        let state = self.sessions.get_mut(sid).ok_or("not_found")?;
        if input_id.is_empty() || !approved(sid, content) {
            return Err("permission_denied");
        }
        if state.snapshot["pending"]
            .as_array()
            .is_some_and(|rows| rows.iter().any(|r| r["status"] == "unknown"))
        {
            return Err("unknown_admission");
        }
        let (_, key) = submit_fingerprint(sid, content)?;
        if let Some((old, request)) = &state.unacked {
            if *old == key {
                return Ok(request.clone());
            }
            return Err("unacknowledged_input");
        }
        let (text, attachments) = stage_user_content(content, cache, max_image, |_| None)?;
        if text.trim().is_empty() && attachments.is_empty() {
            return Err("acp_content_invalid");
        }
        let request =
            json!({"session_id":sid,"input_id":input_id,"text":text,"attachments":attachments});
        state.unacked = Some((key, request.clone()));
        Ok(request)
    }
    pub fn acknowledge(
        &mut self,
        sid: &str,
        input_id: &str,
        aid: Option<&str>,
    ) -> Result<(), &'static str> {
        let state = self.sessions.get_mut(sid).ok_or("not_found")?;
        if !state
            .unacked
            .as_ref()
            .is_some_and(|(_, v)| v["input_id"] == input_id)
        {
            return Err("stale_input");
        }
        if let Some(id) = aid {
            if id.is_empty() {
                return Err("invalid_params");
            }
            if !state.terminals.iter().any(|s| s == id) {
                state.replies.entry(id.into()).or_default();
            }
        }
        state.unacked = None;
        Ok(())
    }
    pub fn cancel(&self, sid: &str) -> Result<Vec<Value>, &'static str> {
        self.authority
            .session(&json!({"session_id":sid}), "session:control")
            .map_err(|_| "permission_denied")?;
        let state = self.sessions.get(sid).ok_or("not_found")?;
        let mut requests: Vec<_> = state
            .replies
            .keys()
            .map(|aid| json!({"session_id":sid,"admission_id":aid}))
            .collect();
        if let Some((_, pending)) = &state.unacked {
            requests.push(json!({"session_id":sid,"input_id":pending["input_id"]}));
        }
        Ok(requests)
    }
    pub fn close_session(&mut self, sid: &str) -> Result<(), &'static str> {
        let state = self.sessions.get(sid).ok_or("not_found")?;
        if state.unacked.is_some() || !state.replies.is_empty() {
            return Err("session_busy");
        }
        self.sessions.remove(sid);
        self.authority.detach(sid);
        Ok(())
    }
    pub fn project(
        &mut self,
        event: &Value,
        generation: u64,
        utc: &str,
        interrupt_prefix: &str,
    ) -> Result<Vec<Value>, &'static str> {
        let sid = event["session_id"].as_str().ok_or("invalid_params")?;
        let state = self.sessions.get_mut(sid).ok_or("session_closed")?;
        if state.generation != generation {
            return Err("stale_generation");
        }
        let kind = event["type"].as_str().ok_or("invalid_params")?;
        let p = &event["payload"];
        match kind {
            "session.replay_gap" => {
                for reply in state.replies.values_mut() {
                    reply.replay_gap();
                }
                state.generation = state
                    .generation
                    .checked_add(1)
                    .ok_or("generation_overflow")?;
                return Err("resume_required");
            }
            "session.usage" => return Ok(usage_update(p).into_iter().collect()),
            "session.updated" | "session.info" => {
                let mut updates = vec![];
                if let Some(title) = p["title"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty() && *s != state.title.as_str())
                {
                    state.title = title.into();
                    updates.push(title_update(title, utc));
                }
                let mode = current_mode(p);
                if p.get("edit_approval_policy").is_some() && state.mode != mode {
                    state.mode = mode.into();
                    updates
                        .push(json!({"sessionUpdate":"current_mode_update","currentModeId":mode}));
                }
                return Ok(updates);
            }
            _ => {}
        }
        let aid = event["admission_id"].as_str().ok_or("missing_admission")?;
        if state.terminals.iter().any(|s| s == aid) {
            return Ok(vec![]);
        }
        let reply = state.replies.get_mut(aid).ok_or("unknown_admission")?;
        let updates = reply.project(aid, kind, p, interrupt_prefix);
        if kind == "message.complete" {
            state.replies.remove(aid);
            state.terminals.push_back(aid.into());
            if state.terminals.len() > 256 {
                state.terminals.pop_front();
            }
        }
        Ok(updates)
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("AMATERAS_INFERENCE_MODEL", InputType::Text, None),
        Input::new("AMATERAS_INFERENCE_PROVIDER", InputType::Text, None),
        Input::new("AMATERAS_MODEL", InputType::Text, None),
    ]
};

crate::native::inputs::fields! {
    Event {
        admission_id,
        payload => {},
        replay_epoch,
        session_id,
        type_field ["type"],
    }
    Message {
        method,
        params,
    }
    Payload {
        already_streamed,
        confirm,
        edit_approval_policy,
        mcp_servers || [],
        operation,
        status,
        title,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Info {
        title,
    }
    Result {
        final_response || "",
        response_reused,
        status,
    }
    Row {
        admission_id,
        status,
        title,
        updated_at,
    }
    Snapshot {
        execution_generation,
        last_sequence => 0,
        prompts => [],
        replay_epoch,
        subscription_id,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Descriptor {
        capabilities => [],
        profile_id,
        session_create => {},
    }
    Flags {
        ignore_user_config,
        safe_mode,
    }
    Frame {
        params => {},
    }
    Receipt {
        admission_id,
        cancelled_input_ids,
        outcome,
        status,
        terminal_input_ids,
    }
    Terminal {
        outcome,
    }
}

crate::native::inputs::required! {
    Adopted {
        subscription_id,
    }
    Ask {
        confirm,
    }
    Event {
        session_id,
    }
    Fresh {
        pending,
    }
    Info {
        cwd,
    }
    Job {
        index_field ["index"],
    }
    Payload {
        execution_generation,
        pending,
        prompt_id,
    }
    Prompt {
        choices,
        edit,
        execution_generation,
        prompt_id,
    }
    Receipt {
        admission_id,
    }
    Refusal {
        confirm_message,
    }
    Result {
        branched_session_id,
    }
    ResumeParams {
        editor,
    }
    Row {
        admission_id,
        cwd,
        session_id,
    }
    Shown {
        mode,
    }
    Snapshot {
        execution_generation,
        messages,
        revision,
        session_id,
        subscription_id,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Choices {
        always ["always"],
        session ["session"],
    }
    Fresh {
        pending ["pending"],
    }
    Info {
        cwd ["cwd"],
    }
    Payload {
        pending ["pending"],
        service_tier ["service_tier"],
    }
    Prompt {
        edit ["edit"],
    }
    ResumeParams {
        editor ["editor"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Flags {
        safe_mode_or_ignore_user_config ["safe_mode", "ignore_user_config"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Ask {
        committed_model,
        committed_provider,
        payload || {},
        target_model,
    }
    Cached {
        last_sequence => 0,
        replay_epoch,
    }
    Fresh {
        last_sequence => 0,
        replay_epoch,
    }
    Prompt {
        command => "",
        description => "",
        jobs,
        kind,
    }
    Refusal {
        target_provider,
    }
    Saved {
        result || {},
    }
}

crate::native::inputs::assign! {
    Cached {
        set_pending ["pending"],
        set_pending_watermark ["_pending_watermark"],
    }
    Params {
        set_admission_ids ["admission_ids"],
        set_input_ids ["input_ids"],
    }
    ResumeParams {
        set_editor ["editor"],
    }
    Submit {
        set_attachments ["attachments"],
    }
}

crate::native::inputs::checks! {
    Flags {
        has_ignore_user_config ["ignore_user_config"] truthy,
        has_safe_mode ["safe_mode"] truthy,
    }
    Message {
        method_is_initialize ["method"] eq => "initialize",
    }
    Payload {
        has_already_streamed ["already_streamed"] truthy,
        operation_is_model ["operation"] eq => "model",
        status_is_confirmation_required ["status"] eq => "confirmation_required",
        status_is_refused ["status"] eq => "refused",
    }
    Receipt {
        status_is_terminal ["status"] eq => "terminal",
        status_is_unknown ["status"] eq => "unknown",
    }
    Result {
        status_is_cancelled ["status"] eq => "cancelled",
        status_is_confirmation_required ["status"] eq => "confirmation_required",
        status_is_deferred ["status"] eq => "deferred",
    }
    Row {
        status_is_started ["status"] eq => "started",
        status_is_unknown ["status"] eq => "unknown",
    }
}
