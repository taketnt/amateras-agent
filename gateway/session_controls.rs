//! Per-transport authority boundary for session RPC. Identity and session
//! ownership come from the authenticated host, never the request body.
use crate::persistence::core::errors::AuthorityRefusal;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
pub type ControlResult<T = Value> = Result<T, AuthorityRefusal>;
pub(crate) fn invalid() -> AuthorityRefusal {
    AuthorityRefusal::new("invalid_params")
}
pub(crate) fn denied() -> AuthorityRefusal {
    AuthorityRefusal::new("permission_denied")
}
pub(crate) fn text(v: &Value) -> ControlResult<&str> {
    v.as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(invalid)
}
pub(crate) fn fields(params: &Value, allowed: &[&str]) -> ControlResult<()> {
    if params
        .as_object()
        .is_some_and(|m| m.keys().all(|k| allowed.contains(&k.as_str())))
    {
        Ok(())
    } else {
        Err(invalid())
    }
}
struct AdmittedSelection {
    session: String,
    request: String,
    references: Vec<Value>,
}

pub struct AuthorityConnection {
    selections: std::collections::VecDeque<AdmittedSelection>,
    subject: String,
    profile: String,
    capabilities: HashSet<String>,
    host_scoped: bool,
    subscriptions: HashMap<String, u64>,
    staged_images: HashMap<String, Vec<Value>>,
    closed: bool,
    pub draining: bool,
}
impl AuthorityConnection {
    /// Build from a verified transport identity, never client-supplied capabilities.
    pub fn new(
        profile: &str,
        instance: &str,
        identity: &Value,
        operator: bool,
    ) -> ControlResult<Self> {
        let subject = text(&identity["user_id"]).map_err(|_| denied())?;
        if profile.is_empty()
            || instance.is_empty()
            || identity.get("instance_id").is_some_and(|id| id != instance)
            || identity.get("profile_id").is_some_and(|id| id != profile)
        {
            return Err(denied());
        }
        let mut capabilities: HashSet<String> = if let Some(raw) = identity.get("capabilities") {
            raw.as_array()
                .ok_or_else(denied)?
                .iter()
                .map(|v| text(v).map(str::to_owned))
                .collect::<ControlResult<_>>()?
        } else {
            [
                "session:read",
                "session:submit",
                "session:control",
                "session:approve",
                "session:respond",
                "session:create",
            ]
            .into_iter()
            .map(str::to_owned)
            .collect()
        };
        capabilities.remove("session:operator");
        if operator {
            capabilities.insert("session:operator".into());
        }
        Ok(Self {
            subject: subject.into(),
            profile: profile.into(),
            capabilities,
            host_scoped: identity["profile_scope"] == "host",
            closed: false,
            draining: false,
            subscriptions: HashMap::new(),
            staged_images: HashMap::new(),
            selections: Default::default(),
        })
    }
    pub fn subject(&self) -> &str {
        &self.subject
    }
    pub fn profile(&self) -> &str {
        &self.profile
    }
    pub fn host_scoped(&self) -> bool {
        self.host_scoped
    }
    pub fn allows(&self, cap: &str) -> bool {
        !self.closed && self.capabilities.contains(cap)
    }
    pub fn authorize(&self, cap: &str, params: &Value) -> ControlResult<()> {
        if self.closed {
            return Err(AuthorityRefusal::new("runtime_retired"));
        }
        if !self.allows(cap) {
            return Err(denied());
        }
        if !params.is_object() {
            return Err(invalid());
        }
        if let Some(profile) = params.get("profile") {
            if profile.as_str() != Some(self.profile()) {
                return Err(AuthorityRefusal::new("profile_mismatch"));
            }
        }
        if self.draining && !matches!(cap, "session:read" | "session:approve" | "session:respond") {
            return Err(AuthorityRefusal::new("runtime_draining"));
        }
        Ok(())
    }
    pub fn attach(
        &mut self,
        sid: &str,
        cursor: u64,
        owner_check: impl FnOnce(&str, &str, &str) -> bool,
    ) -> ControlResult<()> {
        self.authorize("session:read", &json!({}))?;
        if sid.is_empty() || !owner_check(&self.subject, &self.profile, sid) {
            return Err(denied());
        }
        self.subscriptions.insert(sid.into(), cursor);
        Ok(())
    }
    pub fn session<'a>(&self, params: &'a Value, cap: &str) -> ControlResult<&'a str> {
        self.authorize(cap, params)?;
        let sid = text(&params["session_id"])?;
        if !self.subscriptions.contains_key(sid) {
            return Err(denied());
        }
        Ok(sid)
    }
    pub fn detach(&mut self, sid: &str) -> Option<u64> {
        self.selections.retain(|s| s.session != sid);
        self.staged_images.remove(sid);
        self.subscriptions.remove(sid)
    }
    pub fn advance_cursor(&mut self, sid: &str, seq: u64) -> ControlResult<()> {
        let cursor = self.subscriptions.get_mut(sid).ok_or_else(denied)?;
        if seq < *cursor {
            return Err(invalid());
        }
        *cursor = seq;
        Ok(())
    }
    pub fn stage_image(&mut self, sid: &str, reference: Value) -> ControlResult<()> {
        self.stage_batch(sid, vec![reference])
    }

    /// A multi-page attachment must never leave a partially queued document.
    pub(crate) fn stage_batch(&mut self, sid: &str, references: Vec<Value>) -> ControlResult<()> {
        self.session(&json!({"session_id":sid}), "session:submit")?;
        let available =
            super::session_ingress_media::ATTACHMENT_LIMIT.saturating_sub(self.staged(sid).len());
        if references.is_empty()
            || references.len() > available
            || references.iter().any(|v| !v.is_object())
        {
            return Err(invalid());
        }
        self.staged_images
            .entry(sid.into())
            .or_default()
            .extend(references);
        Ok(())
    }
    pub fn staged(&self, sid: &str) -> &[Value] {
        self.staged_images
            .get(sid)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }
    /// Removing a repeated image drops every matching preview. Each clip has
    /// its own remove button even when several share a content address.
    pub fn unstage(&mut self, params: &Value) -> ControlResult {
        fields(params, &["session_id", "profile", "path"])?;
        let sid = self.session(params, "session:submit")?;
        let path = text(&params["path"])?;
        let mut detached = false;
        let mut count = 0;
        if let Some(items) = self.staged_images.get_mut(sid) {
            items.retain(|item| {
                let image = item["mime"]
                    .as_str()
                    .is_some_and(|s| s.starts_with("image/"));
                if item["path"] == path && (image || !detached) {
                    detached = true;
                    return false;
                }
                if image {
                    count += 1;
                }
                true
            });
            if items.is_empty() {
                self.staged_images.remove(sid);
            }
        }
        Ok(json!({"detached":detached,"count":count}))
    }

    /// The callback must return success only after validating the admission
    /// receipt. Borrowing the connection exclusively keeps selection and
    /// consumption atomic with respect to other messages on this transport.
    pub fn submit_with_media(
        &mut self,
        p: &Value,
        explicit_client: bool,
        submit: impl FnOnce(&Self, &Value) -> ControlResult,
    ) -> ControlResult {
        let sid = self.session(p, "session:submit")?;
        let id = p["submission_id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| p["input_id"].as_str())
            .filter(|s| !s.is_empty())
            .ok_or_else(invalid)?;
        if p.get("attachments").is_some() {
            let receipt = submit(self, p)?;
            if receipt["voice_stopped"] != true {
                self.admitted(sid);
            }
            return Ok(receipt);
        }
        if explicit_client {
            return submit(self, p);
        }
        let prior = self
            .selections
            .iter()
            .find(|s| s.session == sid && s.request == id);
        let refs = prior
            .map(|s| s.references.as_slice())
            .unwrap_or_else(|| self.staged(sid));
        let mut payload;
        let params = if refs.is_empty() {
            p
        } else {
            payload = p.clone();
            payload["attachments"] = Value::Array(refs.to_vec());
            &payload
        };
        let receipt = submit(self, params)?;
        if prior.is_none() && receipt["voice_stopped"] != true {
            // Even an empty choice must survive a retry after another upload.
            let references = self.staged_images.remove(sid).unwrap_or_default();
            self.selections.push_back(AdmittedSelection {
                session: sid.into(),
                request: id.into(),
                references,
            });
            if self.selections.len() > 64 {
                self.selections.pop_front();
            }
        }
        Ok(receipt)
    }

    pub fn admitted(&mut self, sid: &str) {
        self.staged_images.remove(sid);
    }
    pub fn close(&mut self) {
        self.closed = true;
        self.subscriptions.clear();
        self.staged_images.clear();
        self.selections.clear();
        self.capabilities.clear();
    }
    pub fn dispatch(
        &self,
        request: &Value,
        handler: impl FnOnce(&str, &Value) -> ControlResult,
    ) -> Value {
        let id = &request["id"];
        let checked = || -> ControlResult {
            if request.get("jsonrpc").is_some_and(|v| v != "2.0") {
                return Err(invalid());
            }
            let method = text(&request["method"])?;
            let empty = json!({});
            let p = request.get("params").unwrap_or(&empty);
            if super::session_prompt_history::history_method(method) {
                super::session_prompt_history::authorize(self, method, p)?;
            } else if let Some((cap, _)) = super::session_group_controls::method_spec(method) {
                self.authorize(cap, p)?;
                super::session_group_controls::validate(self, method, p)?;
            } else {
                let cap = match method {
                    "ping"
                    | "runtime.describe"
                    | "session.list"
                    | "session.active_list"
                    | "session.resume"
                    | "rollback.file_history"
                    | "complete.path"
                    | "session.info"
                    | "session.events.since"
                    | "session.detach"
                    | "prompt.receipt"
                    | "config.get"
                    | "session.transcript"
                    | "session.account_usage"
                    | "session.worktrees"
                    | "session.export"
                    | "rollback.session_diff"
                    | "session.stats" => "session:read",
                    "session.create" => "session:create",
                    "rollback.file_restore"
                    | "session.automation"
                    | "session.control"
                    | "session.interrupt"
                    | "session.mutate"
                    | "session.steer"
                    | "session.redirect"
                    | "config.set"
                    | "prompt.cancel"
                    | "prompt.resolve_unknown"
                    | "prompt.steer_queued"
                    | "prompt.recheck_detached_hold"
                    | "prompt.replace_queued"
                    | "prompt.send_queued_next"
                    | "prompt.resume_queue" => "session:control",
                    "prompt.submit" | "image.attach_bytes" | "media.attach_bytes" => {
                        "session:submit"
                    }
                    "approval.respond" => "session:approve",
                    "clarify.respond" | "clarify.lock" => "session:respond",
                    _ => return Err(AuthorityRefusal::new("unknown_method")),
                };
                if matches!(
                    method,
                    "ping"
                        | "runtime.describe"
                        | "session.list"
                        | "session.active_list"
                        | "session.create"
                        | "session.resume"
                        | "clarify.lock"
                ) {
                    self.authorize(cap, p)?
                } else {
                    self.session(p, cap)?;
                }
                if method == "prompt.replace_queued" {
                    self.authorize("session:submit", p)?
                }
            }
            handler(method, p)
        };
        match checked() {
            Ok(value) => json!({"jsonrpc":"2.0","id":id,"result":value}),
            Err(e) => {
                let code = match e.reason.as_str() {
                    "unknown_method" => -32601,
                    "storage_unavailable" => 5001,
                    _ => 4001,
                };
                let mut data = json!({"reason":e.reason});
                if let Some(field) = e.field {
                    data["field"] = json!(field)
                }
                json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":e.reason,"data":data}})
            }
        }
    }
}

impl AuthorityConnection {
    pub fn request_viewer<'a>(
        &self,
        scope: &'a super::session_server_requests::Scope,
        transport: u64,
    ) -> super::session_server_requests::Viewer<'a> {
        super::session_server_requests::Viewer {
            scope,
            transport,
            attached: self.profile() == scope.profile
                && self.subscriptions.contains_key(&scope.session),
            respond: self.allows("session:respond"),
        }
    }
    /// The host supplies the attached stream incarnation, never a client-provided generation.
    pub fn lock_answer(
        &self,
        requests: &mut super::session_server_requests::ServerRequests,
        scope: &super::session_server_requests::Scope,
        transport: u64,
        params: &Value,
    ) -> ControlResult {
        self.authorize("session:respond", params)?;
        fields(params, &["profile", "request_id", "question_id", "answer"])?;
        let viewer = self.request_viewer(scope, transport);
        super::session_clarify_lock::clarify_lock(requests, &viewer, params)
            .map_err(AuthorityRefusal::new)
    }
}

pub fn matches_connection_local_methods(value: &str) -> bool {
    matches!(value, "client.capabilities" | "client.activity")
}

crate::native::patterns::compiled!(END_REASON_PATTERN, r#"\A(?:[a-z][a-z_]{0,31})\z"#);

crate::native::inputs::fields! {
    Params {
        accept_hooks,
        admission_id,
        admission_ids,
        cursor,
        display_projection,
        end_reason,
        execution_generation,
        hold_queue,
        include_result,
        input_id,
        input_ids,
        interrupt_admission_id,
        last_seen => 0,
        limit => 200,
        max_bytes,
        observe_computer,
        omit_messages,
        picker => false,
        profile,
        query,
        queued,
        replay_epoch,
        request_id,
        reset_to_session_id,
        source,
        submission_id,
        text,
        workspace,
    }
    Request {
        id,
        method,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        branched_session_id,
    }
    Row {
        archived,
        display_metadata,
        hidden,
        message_count => 0,
        model,
        source,
        started_at,
        title || "",
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Frame {
        id,
    }
    Policy {
        source,
    }
}

crate::native::inputs::required! {
    Frame {
        seq,
    }
    Identity {
        capabilities,
    }
    Params {
        admission_id,
        answer,
        attachments,
        choice,
        editor,
        execution_generation,
        include,
        latest,
        prompt_id,
        request_id,
        session_id,
        source,
        subscription_id,
        title,
    }
    Receipt {
        session_id,
    }
    Replay {
        events,
        replay_epoch,
        snapshot_required,
    }
    Row {
        generation,
        row_id,
        started_at,
    }
    Saved {
        result,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Identity {
        capabilities ["capabilities"],
    }
    Params {
        attachments ["attachments"],
        include ["include"],
        latest ["latest"],
        scope ["scope"],
        skills ["skills"],
        title ["title"],
    }
    Row {
        row_id ["row_id"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Params {
        submission_id_or_input_id ["submission_id", "input_id"],
    }
    Row {
        hidden_or_archived ["hidden", "archived"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Client {
        kind,
    }
    Identity {
        native_bootstrap,
        user_id,
    }
    Saved {
        usage || {},
    }
}

crate::native::inputs::edits! {
    Params {
        pop_cols remove ["cols"] => null,
        pop_hidden remove ["hidden"] => false,
        pop_title remove ["title"],
        setdefault_follow_profile_config insert ["follow_profile_config"] => true,
    }
}

crate::native::inputs::assign! {
    Data {
        set_admitted ["admitted"] => false,
    }
    Display {
        set_display_messages ["display_messages"],
    }
    Out {
        set_result ["result"],
        set_steer_evidence ["steer_evidence"],
        set_usage ["usage"],
    }
    Payload {
        set_attachments ["attachments"],
        set_client ["client"],
    }
    Result {
        set_detached ["detached"] => true,
        set_hold_stored ["hold_stored"] => false,
    }
    Transcript {
        set_messages ["messages"],
    }
}

crate::native::inputs::checks! {
    Identity {
        native_bootstrap_is_true ["native_bootstrap"] eq => true,
    }
    Params {
        accept_hooks_is_true ["accept_hooks"] eq => true,
        editor_is_not_null ["editor"] ne => null,
        has_display_projection ["display_projection"] truthy,
        has_include_hidden ["include_hidden"] truthy,
        hold_queue_is_true ["hold_queue"] eq => true,
        include_result_is_true ["include_result"] eq => true,
        omit_messages_is_true ["omit_messages"] eq => true,
        scope_is_stored ["scope"] eq => "stored",
        source_is_desktop ["source"] eq => "desktop",
    }
    Policy {
        source_is_not_oneshot ["source"] ne => "oneshot",
    }
    Row {
        has_archived ["archived"] truthy,
    }
}

impl AuthorityConnection {
    pub(crate) fn control_actor(
        &self,
        p: &Value,
        transport: &str,
    ) -> ControlResult<super::session_contract::SessionActor> {
        self.session(p, "session:control")?;
        if transport.trim().is_empty() {
            return Err(denied());
        }
        Ok(super::session_contract::SessionActor {
            subject: self.subject.clone(),
            profile_id: self.profile.clone(),
            capabilities: self.capabilities.iter().cloned().collect(),
            transport_id: transport.into(),
        })
    }
}
