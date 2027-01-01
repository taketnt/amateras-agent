use super::{
    protocol::*,
    security::{wrap_inbound, Request, Security},
};
use serde_json::{json, Value};
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

/// The host owns provider selection and the dispatch queue. It supplies
/// unique IDs and UTC timestamps without accepting either from remote peers.
pub trait Host: Send + Sync {
    fn new_id(&self) -> String;
    fn now_iso(&self) -> String;
    fn dispatch(&self, task: &Task, input: &str) -> Result<String, String>;
    fn redact(&self, text: &str) -> String;
}
pub enum Reply {
    Json(Value),
    Events(String),
}
impl From<Value> for Reply {
    fn from(v: Value) -> Self {
        Self::Json(v)
    }
}

pub struct Adapter<H> {
    pub host: H,
    pub security: Security,
    agent: String,
    tenant: String,
    pub max_turns: usize,
    pub rate_limit: usize,
    pub journal: Option<Journal>,
    tasks: Mutex<TaskStore>,
}
impl<H: Host> Adapter<H> {
    pub fn new(host: H, security: Security, agent: String, tenant: String) -> Self {
        Self {
            host,
            security,
            agent,
            tenant,
            max_turns: 5,
            rate_limit: 60,
            journal: None,
            tasks: Mutex::default(),
        }
    }
    pub fn fail_orphans(&self, timeout: Duration) -> Result<usize, String> {
        let now = self.host.now_iso();
        Ok(self
            .tasks
            .lock()
            .map_err(|_| "task store unavailable")?
            .fail_orphans(timeout, Instant::now(), &now))
    }
    pub fn handle(&self, request: &Request<'_>, body: &[u8]) -> Reply {
        let peer = match self.security.authenticate(request) {
            Ok(peer) => peer,
            Err("untrusted peer") => return error(&Value::Null, -32052, "untrusted peer").into(),
            Err(_) => return error(&Value::Null, -32050, "unauthorized").into(),
        };
        if body.len() > 1048576 {
            return error(&Value::Null, -32602, "request too large").into();
        }
        let Ok(rpc) = serde_json::from_slice::<Value>(body) else {
            return error(&Value::Null, -32700, "parse error").into();
        };
        let id = &rpc["id"];
        let method = text(&rpc["method"]);
        let params = &rpc["params"];
        if rpc["jsonrpc"] != "2.0"
            || method.is_empty()
            || (!params.is_null() && !params.is_object())
            || !(id.is_string() || id.is_number() || id.is_null())
        {
            return error(&Value::Null, -32600, "invalid request").into();
        }
        if params
            .get("tenant")
            .is_some_and(|v| v != &self.tenant && v != "")
        {
            return error(id, -32602, "tenant mismatch").into();
        }
        let scope = Scope {
            agent: self.agent.clone(),
            tenant: self.tenant.clone(),
            owner: peer.clone(),
        };
        let unavailable = || Reply::Json(error(id, -32603, "task store unavailable"));
        let Ok(mut tasks) = self.tasks.lock() else {
            return unavailable();
        };
        let now = Instant::now();
        if !tasks.allow(&peer, self.rate_limit, now) {
            return error(id, -32051, "rate limited").into();
        }
        match method {
            "ListTasks" | "tasks/list" => result(id, tasks.list(&scope, params)).into(),
            "GetTask" | "tasks/get" | "CancelTask" | "tasks/cancel" | "SubscribeToTask"
            | "tasks/subscribe" => {
                let key = params["taskId"]
                    .as_str()
                    .filter(|v| !v.is_empty())
                    .unwrap_or(text(&params["id"]));
                let Some(task) = tasks.get(&scope, key) else {
                    return error(id, -32001, "task not found").into();
                };
                if matches!(method, "SubscribeToTask" | "tasks/subscribe") {
                    return Reply::Events(task.stream(id));
                }
                if matches!(method, "CancelTask" | "tasks/cancel") {
                    if terminal(task.state) {
                        return error(id, -32002, "task not cancelable").into();
                    }
                    return match tasks.complete(
                        &scope,
                        key,
                        CANCELED,
                        String::new(),
                        self.host.now_iso(),
                    ) {
                        Some(t) => result(id, t.wire(true)).into(),
                        None => error(id, -32002, "task not cancelable").into(),
                    };
                }
                result(id, task.wire(true)).into()
            }
            "SendMessage" | "message/send" | "SendStreamingMessage" | "message/stream" => {
                let msg = &params["message"];
                if !msg.is_object() || !msg["parts"].is_array() {
                    return error(id, -32602, "expected message parts").into();
                }
                let mut ctx = msg["contextId"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(text(&params["contextId"]))
                    .to_owned();
                if ctx.is_empty() {
                    ctx = format!("ctx-{}", self.host.new_id());
                }
                let input = extract_text(params);
                let reason = if input.is_empty() {
                    Some("Empty task — nothing to do.")
                } else if !safe_context_id(&ctx) || ctx.len() > 1024 {
                    Some("Invalid contextId")
                } else if tasks.track(&scope, &ctx, now) > self.max_turns.clamp(1, 20) {
                    Some("Anti-loop limit exceeded. Start a new context.")
                } else {
                    None
                };
                let task = Task {
                    scope: scope.clone(),
                    id: format!("task-{}", self.host.new_id()),
                    context: ctx,
                    state: WORKING,
                    reply: String::new(),
                    timestamp: self.host.now_iso(),
                    created: now,
                };
                if !tasks.create(task.clone()) {
                    return error(id, -32603, "duplicate task ID").into();
                }
                drop(tasks);
                let (state, reply) = if let Some(reason) = reason {
                    (REJECTED, reason.to_owned())
                } else {
                    let logged = self.journal.as_ref().is_none_or(|log| {
                        log.persist_message(
                            &scope,
                            &task.context,
                            "user",
                            &self.host.redact(&input),
                            &task.id,
                            text(&msg["messageId"]),
                        )
                        .is_ok()
                    });
                    if !logged {
                        (REJECTED, "Conversation unavailable".to_string())
                    } else {
                        match self.host.dispatch(&task, &wrap_inbound(&peer, &input)) {
                            Err(_) => (FAILED, "Agent task failed".into()),
                            Ok(raw) => {
                                let clean = self.host.redact(&raw);
                                let trimmed = clean.trim();
                                if trimmed.to_ascii_uppercase().starts_with("[INPUT_REQUIRED]") {
                                    (
                                        INPUT_REQUIRED,
                                        trimmed["[INPUT_REQUIRED]".len()..].trim().to_owned(),
                                    )
                                } else {
                                    (COMPLETED, clean)
                                }
                            }
                        }
                    }
                };
                let Ok(mut tasks) = self.tasks.lock() else {
                    return unavailable();
                };
                let Some(done) = tasks
                    .complete(&scope, &task.id, state, reply, self.host.now_iso())
                    .or_else(|| tasks.get(&scope, &task.id).cloned())
                else {
                    return unavailable();
                };
                drop(tasks);
                if let Some(journal) = &self.journal {
                    if matches!(done.state, COMPLETED | INPUT_REQUIRED) {
                        let _ = journal.persist_message(
                            &scope,
                            &done.context,
                            "agent",
                            &done.reply,
                            &done.id,
                            "",
                        );
                    }
                }
                match method {
                    "SendStreamingMessage" | "message/stream" => Reply::Events(done.stream(id)),
                    "SendMessage" => result(id, json!({"task":done.wire(true)})).into(),
                    _ => result(id, done.wire(true)).into(),
                }
            }
            _ => error(id, -32601, "method not found").into(),
        }
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("A2A_REPLY_TIMEOUT", InputType::Number, Some("300")),
        Input::new("AMATERAS_PROFILE", InputType::Text, None),
    ]
};

crate::hermes_cli::config::readers! {
    Cfg {
        a2a_served_agents,
        url,
        push_notification_config_url ["pushNotificationConfig", "url"],
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        failed,
        final_response || "",
    }
    Row {
        slug || "",
        tenant || "",
    }
}

pub const DEFAULT_PORT: usize = 9900;
pub const MAX_BODY: usize = 1_048_576;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Cfg {
        a2a || {},
        push_notification_config ["pushNotificationConfig"] || {},
    }
    Params {
        config || {},
        config_id ["configId"] || "",
        configuration || {},
        context_id ["contextId"] || "",
        include_artifacts ["includeArtifacts"] => false,
        page_size ["pageSize"] || 50,
        push_notification_config ["pushNotificationConfig"],
        state || "",
        status,
    }
    Rec {
        reply => "",
    }
    Receipt {
        outcome,
        result || {},
    }
    Route {
        error,
    }
    Terminal {
        status => {},
    }
}

crate::native::inputs::required! {
    Metadata {
        notify,
    }
    Pending {
        context_id,
        created_iso,
        future,
        peer,
        started,
        task_id,
    }
    Rec {
        context_id,
        created_iso,
        state,
        task_id,
    }
    Req {
        params,
    }
    Route {
        agent,
        subpath,
    }
    Terminal {
        context_id ["contextId"],
        id,
        status,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Agent {
        profile_or_slug ["profile", "slug"],
    }
    Extra {
        agents_or_served_agents ["agents", "served_agents"],
    }
    Params {
        id_or_configid ["id", "configId"],
        pushnotificationconfig_or_config ["pushNotificationConfig", "config"],
        status_or_state ["status", "state"],
        taskid_or_id ["taskId", "id"],
    }
    Val {
        advertised_toolsets_or_toolsets_or_capabilities ["advertised_toolsets", "toolsets", "capabilities"],
        slug_or_id ["slug", "id"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Agent {
        description,
        local => true,
        name,
        path => "",
        profile,
        tenant || "",
        timeout,
    }
    Cfg {
        a2a_served_agents,
        url,
    }
    Extra {
        advertised_toolsets || [],
        agents,
        served_agents,
    }
    Req {
        id,
        method => "",
        params,
    }
    Val {
        advertised_toolsets,
        capabilities || [],
        id,
        path,
        profile,
        slug,
        tenant,
        toolsets,
    }
}

crate::native::inputs::assign! {
    Payload {
        set_served_agents ["served_agents"],
    }
}

crate::native::inputs::checks! {
    Agent {
        slug_is_empty_string ["slug"] eq => "",
    }
    Receipt {
        outcome_is_completed ["outcome"] eq => "completed",
    }
}

crate::native::inputs::normalized! {
    Agent {
        slug_strip ["slug"] trim false true => "",
    }
}
