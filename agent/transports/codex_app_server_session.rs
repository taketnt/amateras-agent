//! A host drives this session with explicit requests and confirmed replies.
use super::{
    codex_app_server::CodexAppServerClient as Client, codex_event_projector::CodexEventProjector,
};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

#[derive(Default, Debug)]
pub struct TurnResult {
    pub final_text: String,
    pub projected_messages: Vec<Value>,
    pub tool_iterations: usize,
    pub interrupted: bool,
    pub error: Option<String>,
    pub turn_id: String,
    pub thread_id: String,
    pub submitted_user_text: Option<String>,
    pub token_usage_last: Option<Value>,
    pub model_context_window: Option<u64>,
    pub compacted: bool,
    pub context_window_exceeded: bool,
    pub should_retire: bool,
    pub completion_unconfirmed: bool,
}
fn id(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| !s.trim().is_empty())
}
pub fn notification_scope_ids(note: &Value) -> (Option<&str>, Option<&str>) {
    let p = &note["params"];
    let turn = &p["turn"];
    let item = &p["item"];
    let thread = [p, turn, item]
        .into_iter()
        .find_map(|v| id(&v["threadId"]).or_else(|| id(&v["thread_id"])));
    let turn = [
        &p["turnId"],
        &p["turn_id"],
        &turn["id"],
        &turn["turnId"],
        &item["turnId"],
        &item["turn_id"],
    ]
    .into_iter()
    .find_map(id);
    (thread, turn)
}
pub fn notification_belongs_to_turn(note: &Value, thread: &str, turn: &str) -> bool {
    let p = &note["params"];
    if thread.is_empty()
        || turn.is_empty()
        || notification_scope_ids(note) != (Some(thread), Some(turn))
    {
        return false;
    }
    for src in [p, &p["turn"], &p["item"]] {
        for (k, expected) in [
            ("threadId", thread),
            ("thread_id", thread),
            ("turnId", turn),
            ("turn_id", turn),
        ] {
            if src.get(k).is_some_and(|v| v != expected) {
                return false;
            }
        }
    }
    p["turn"].get("id").is_none_or(|v| v == turn)
}
pub fn build_turn_input(input: &Value) -> Result<(Vec<Value>, String), String> {
    if let Some(s) = input.as_str() {
        return Ok((vec![json!({"type":"text","text":s})], s.into()));
    }
    let mut text = vec![];
    let mut images = vec![];
    for part in input.as_array().ok_or("Invalid turn input")? {
        if let Some(s) = part.as_str() {
            text.push(s);
            continue;
        }
        match part["type"].as_str() {
            Some("text" | "input_text") => text.push(
                part["text"]
                    .as_str()
                    .or_else(|| part["content"].as_str())
                    .unwrap_or(""),
            ),
            Some("image_url" | "image" | "input_image" | "localImage") => {
                let reference = ["image_url", "url", "path", "image"]
                    .into_iter()
                    .find_map(|k| {
                        let v = &part[k];
                        id(v).or_else(|| id(&v["url"])).or_else(|| id(&v["path"]))
                    })
                    .ok_or("Missing image reference")?
                    .trim();
                if reference.starts_with("data:image/") {
                    images.push(json!({"type":"image","url":reference}))
                } else {
                    let path = reference.strip_prefix("file://").unwrap_or(reference);
                    if !std::path::Path::new(path).is_absolute()
                        || path.starts_with("//")
                        || path.contains("://")
                    {
                        return Err("Only local image inputs accepted".into());
                    }
                    images.push(json!({"type":"localImage","path":path}))
                }
            }
            _ => return Err("Unsupported turn input".into()),
        }
    }
    let mut text = text.join("\n\n").trim().to_owned();
    if text.is_empty() && !images.is_empty() {
        text = "What do you see in this image?".into()
    }
    let mut items = vec![json!({"type":"text","text":text})];
    items.extend(images);
    Ok((items, text))
}
pub struct CodexAppServerSession {
    generation: u64,
    thread: String,
    seen: HashSet<String>,
    projector: CodexEventProjector,
    pending_changes: HashMap<String, Value>,
    requests: HashSet<String>,
    active: Option<TurnResult>,
    pending_start: Option<(u64, String)>,
    retired: bool,
}
impl CodexAppServerSession {
    pub fn from_thread(
        client: &Client,
        reply: &Value,
        resume: Option<&str>,
    ) -> Result<Self, String> {
        let thread = id(&reply["thread"]["id"])
            .or_else(|| id(&reply["threadId"]))
            .ok_or("Unconfirmed thread")?;
        if !client.initialized() || resume.is_some_and(|prior| prior != thread) {
            return Err("Thread resume refused".into());
        }
        Ok(Self {
            generation: client.generation(),
            thread: thread.into(),
            seen: HashSet::new(),
            projector: Default::default(),
            pending_changes: HashMap::new(),
            requests: HashSet::new(),
            active: None,
            pending_start: None,
            retired: false,
        })
    }
    fn check(&self, client: &Client) -> Result<(), String> {
        if self.retired || client.generation() != self.generation || !client.initialized() {
            return Err("Stale Codex transport".into());
        }
        Ok(())
    }
    pub fn start_turn(
        &mut self,
        client: &mut Client,
        input: &Value,
        approve: impl FnOnce(&Value) -> bool,
    ) -> Result<Value, String> {
        self.check(client)?;
        if self.active.is_some() || self.pending_start.is_some() {
            return Err("Turn already in progress".into());
        }
        let (items, text) = build_turn_input(input)?;
        let params = json!({"threadId":self.thread,"input":items,"approvalPolicy":"on-request","sandboxPolicy":{"type":"readOnly"}});
        if !approve(&params) {
            return Err("Turn not approved".into());
        }
        let req = client.request("turn/start", params, Duration::from_secs(30))?;
        self.pending_start = Some((req["id"].as_u64().ok_or("Missing request id")?, text));
        Ok(req)
    }
    pub fn confirm_turn(&mut self, client: &mut Client) -> Result<bool, String> {
        self.check(client)?;
        let (request, text) = self.pending_start.as_ref().ok_or("No pending turn")?;
        let Some(reply) = client.take_reply(*request) else {
            return Ok(false);
        };
        let turn = reply.as_ref().ok().and_then(|r| id(&r["turn"]["id"]));
        let Some(turn) = turn.filter(|t| self.seen.insert((*t).into())) else {
            self.retired = true;
            return Err("Turn start unconfirmed. Do not resend.".into());
        };
        self.active = Some(TurnResult {
            thread_id: self.thread.clone(),
            turn_id: turn.into(),
            submitted_user_text: Some(text.clone()),
            ..Default::default()
        });
        self.pending_start = None;
        self.pending_changes.clear();
        self.projector = Default::default();
        Ok(true)
    }
    pub fn request_interrupt(&mut self, client: &mut Client) -> Result<Value, String> {
        self.check(client)?;
        let active = self.active.as_mut().ok_or("No active turn")?;
        if active.interrupted {
            return Err("Interrupt already requested".into());
        }
        let req = client.request(
            "turn/interrupt",
            json!({"threadId":self.thread,"turnId":active.turn_id}),
            Duration::from_secs(10),
        )?;
        active.interrupted = true;
        Ok(req)
    }
    pub fn request_steer(
        &self,
        client: &mut Client,
        text: &str,
        approve: impl FnOnce(&Value) -> bool,
    ) -> Result<Value, String> {
        self.check(client)?;
        let active = self
            .active
            .as_ref()
            .filter(|a| !a.interrupted)
            .ok_or("No active turn")?;
        let params = json!({"threadId":self.thread,"expectedTurnId":active.turn_id,"input":[{"type":"text","text":text.trim()}]});
        if text.trim().is_empty() || !approve(&params) {
            return Err("Steer not approved".into());
        }
        client.request("turn/steer", params, Duration::from_secs(10))
    }
    pub fn handle_server_request(
        &mut self,
        generation: u64,
        request: &Value,
        approve: impl FnOnce(&str, &Value) -> bool,
    ) -> Value {
        let rid = &request["id"];
        let Some(turn) = &self.active else {
            return Client::respond_error(rid, -32600, "Inactive turn");
        };
        if self.retired
            || generation != self.generation
            || turn.interrupted
            || !(rid.is_string() || rid.is_number())
            || !notification_belongs_to_turn(request, &self.thread, &turn.turn_id)
            || !self.requests.insert(rid.to_string())
        {
            return Client::respond_error(rid, -32600, "Unverified request");
        }
        let method = request["method"].as_str().unwrap_or("");
        let mut params = request["params"].clone();
        let accepted = match method {
            "item/commandExecution/requestApproval" => {
                id(&params["command"]).is_some() && approve(method, &params)
            }
            "item/fileChange/requestApproval" => {
                if let Some(changes) = params["itemId"]
                    .as_str()
                    .and_then(|k| self.pending_changes.get(k))
                {
                    params["changes"] = changes.clone();
                    approve(method, &params)
                } else {
                    false
                }
            }
            "item/permissions/requestApproval" => false,
            "mcpServer/elicitation/request" => {
                return Client::respond(rid, &json!({"action":"decline","content":null}))
            }
            _ => return Client::respond_error(rid, -32601, "Unsupported method"),
        };
        Client::respond(
            rid,
            &json!({"decision":if accepted{"accept"}else{"decline"}}),
        )
    }
    pub fn absorb_notification(&mut self, generation: u64, note: &Value) -> Option<TurnResult> {
        let turn = self.active.as_mut()?;
        if self.retired
            || generation != self.generation
            || !notification_belongs_to_turn(note, &self.thread, &turn.turn_id)
        {
            return None;
        }
        let p = &note["params"];
        let item = &p["item"];
        let method = note["method"].as_str()?;
        if method == "thread/tokenUsage/updated" {
            let usage = &p["tokenUsage"];
            if usage["last"].is_object() {
                turn.token_usage_last = Some(usage["last"].clone())
            }
            if let Some(n) = usage["modelContextWindow"].as_u64() {
                turn.model_context_window = Some(n)
            }
        }
        if method == "thread/compacted" || item["type"] == "contextCompaction" {
            turn.compacted = true
        }
        if let Some(key) = id(&item["id"]) {
            if method == "item/started"
                && item["type"] == "fileChange"
                && item["changes"].as_array().is_some_and(|a| !a.is_empty())
            {
                self.pending_changes
                    .insert(key.into(), item["changes"].clone());
            } else if method == "item/completed" {
                self.pending_changes.remove(key);
            }
        }
        let projection = self.projector.project(note);
        turn.projected_messages.extend(projection.messages);
        turn.tool_iterations += projection.is_tool_iteration as usize;
        if let Some(text) = projection.final_text {
            if text.contains("<turn_aborted>") || text.contains("<turn_aborted/>") {
                turn.interrupted = true;
                turn.error = Some("Codex reported turn_aborted".into())
            }
            turn.final_text = text;
        }
        if method == "error" || method == "turn/completed" {
            let error = if method == "error" {
                &p["error"]
            } else {
                &p["turn"]["error"]
            };
            let low = error.to_string().to_ascii_lowercase();
            turn.context_window_exceeded |= [
                "contextwindowexceeded",
                "context_length_exceeded",
                "context window",
            ]
            .iter()
            .any(|s| low.contains(*s));
        }
        if method != "turn/completed" {
            return None;
        }
        match p["turn"]["status"].as_str() {
            Some("completed") if p["turn"]["error"].is_null() => {}
            Some("interrupted" | "cancelled") => turn.interrupted = true,
            Some("failed") => turn.error = Some("Codex turn failed".into()),
            _ => return self.retire(),
        }
        self.active.take()
    }
    pub fn retire(&mut self) -> Option<TurnResult> {
        self.retired = true;
        let mut turn = self.active.take().or_else(|| {
            self.pending_start.take().map(|(_, text)| TurnResult {
                thread_id: self.thread.clone(),
                submitted_user_text: Some(text),
                ..Default::default()
            })
        })?;
        turn.should_retire = true;
        turn.completion_unconfirmed = true;
        turn.error = Some("Codex completion unconfirmed. Do not replay automatically.".into());
        Some(turn)
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new(
        "AMATERAS_TERMINAL_SECURITY_MODE",
        InputType::Text,
        None,
    )]
};

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct ServerRequestRouting {
        auto_approve_exec: bool => false,
        auto_approve_apply_patch: bool => false,
    }
}

pub fn lookup_approval_choice_to_decision(key: &str) -> Option<&'static str> {
    match key {
        "once" => Some("accept"),
        "session" | "always" => Some("acceptForSession"),
        _ => None,
    }
}

crate::native::inputs::fields! {
    Params {
        command || "",
        cwd,
        developer_instructions ["developerInstructions"],
        grant_root ["grantRoot"],
        item_id ["itemId"] || "",
        reason,
        server_name ["serverName"] || "",
        thread_id ["threadId"],
        turn || {},
        turn_id ["turnId"],
    }
    Response {
        turn_id ["turnId"],
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Error {
        codex_error_info ["codexErrorInfo"],
        message,
    }
    Item {
        changes || [],
        content || "",
        id || "",
        image,
        image_url,
        path,
        text,
        type_field ["type"],
        url,
    }
    Result {
        session_id ["sessionId"],
        thread || {},
        thread_id ["threadId"],
    }
}

pub const STDERR_TAIL_LINES: usize = 12;

crate::native::inputs::required! {
    Ch {
        path,
    }
    Params {
        reason,
    }
    TurnObj {
        error,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Item {
        image_url_or_url_or_path_or_image ["image_url", "url", "path", "image"],
        text_or_content ["text", "content"],
    }
    Ref {
        url_or_path ["url", "path"],
    }
    Result {
        sessionid_or_threadid ["sessionId", "threadId"],
    }
    ThreadObj {
        id_or_sessionid ["id", "sessionId"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Ch {
        kind || {},
        path,
    }
    Note {
        params || {},
    }
    Pending {
        method,
    }
    Ref {
        path,
        url,
    }
    Req {
        id,
        method => "",
        params || {},
    }
    ThreadObj {
        id,
        session_id ["sessionId"],
    }
    Ts {
        turn || {},
    }
    TurnObj {
        error,
        id,
        status,
    }
}

crate::native::inputs::assign! {
    Params {
        set_developer_instructions ["developerInstructions"],
        set_effort ["effort"],
        set_model ["model"],
        set_model_provider ["modelProvider"],
        set_service_tier ["serviceTier"],
    }
}

crate::native::inputs::checks! {
    Error {
        codex_error_info_is_contextwindowexceeded ["codexErrorInfo"] eq => "contextWindowExceeded",
    }
    Item {
        type_is_contextcompaction ["type"] eq => "contextCompaction",
        type_is_not_filechange ["type"] ne => "fileChange",
    }
    Note {
        method_is_error ["method"] eq => "error",
    }
    Params {
        has_reason ["reason"] truthy,
    }
    Result {
        has_session_id ["sessionId"] truthy,
    }
    ThreadObj {
        has_session_id ["sessionId"] truthy,
    }
}
