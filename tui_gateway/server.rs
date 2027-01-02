//! Synchronous dispatch for an authenticated connection. The host owns the run loop.
use super::{
    contracts::registry::{lookup, Kind},
    method_ctx::Handler,
    rpc_dispatch::{checked, error, parse, validate},
    session_transports::Transport,
    ws_legacy_fallback::{interactive, legacy_fallback_allowed},
};
use crate::gateway::{
    session_controls::{denied, invalid, ControlResult},
    session_group_controls,
    session_hello::{self, HelloHost},
};
use serde_json::{json, Value};

struct Handshake<'a, H> {
    link: &'a mut Transport,
    host: &'a mut H,
}
impl<H: Handler> HelloHost for Handshake<'_, H> {
    fn interactive(&self, _: &str) -> bool {
        interactive(&self.link.actor)
    }
    fn apply_capabilities(&mut self, p: &Value) -> ControlResult {
        Ok(self.link.declaration.apply(p))
    }
    fn report_activity(&mut self, p: &Value) -> ControlResult<()> {
        self.host.activity(&self.link.actor, p)
    }
    fn events_since(
        &mut self,
        profile: Option<&str>,
        sid: &str,
        seen: u64,
        epoch: Option<&str>,
        budget: Option<usize>,
    ) -> ControlResult {
        let link = &mut self.link;
        if profile.is_some_and(|v| v != link.actor.profile()) {
            return Err(denied());
        }
        self.host.owner(&link.actor, sid)?;
        let mut page = link.replay.read_since(
            sid,
            seen,
            epoch,
            Some(budget.unwrap_or(4 << 20).min(4 << 20)),
        );
        if link.declaration.server_requests {
            let mut frames = link.requests.open(sid);
            if let Some(b) = self
                .host
                .clarifications(&link.actor)
                .filter(|b| b.scope.session == sid)
            {
                frames.extend(b.open(&link.actor)?);
            }
            page["open_requests"] = json!(frames)
        }
        Ok(page)
    }
}
impl Transport {
    fn expire(&mut self, host: &mut impl Handler, now: u64) {
        for answer in self.requests.expire(now) {
            if host.owns(&self.actor, &answer.session) {
                host.answer(&self.actor, answer)
            }
        }
    }
    pub fn poll(&mut self, host: &mut impl Handler, now: u64) -> ControlResult<Option<Value>> {
        use super::method_ctx::Outgoing;
        self.expire(host, now);
        self.actor.authorize("session:read", &json!({}))?;
        if self.declaration.server_requests {
            if let Some(batch) = host.clarifications(&self.actor) {
                let sid = &batch.scope.session;
                if self.subscriptions.active(sid) && self.actor.allows("session:respond") {
                    host.owner(&self.actor, sid)?;
                    let frames = batch.open(&self.actor)?;
                    let (generation, seen) = self.delivered_batches.entry(sid.clone()).or_default();
                    if *generation != batch.scope.stream_generation {
                        seen.clear();
                        *generation = batch.scope.stream_generation;
                    }
                    let live: std::collections::HashSet<_> =
                        frames.iter().filter_map(|f| f["id"].as_str()).collect();
                    seen.retain(|id| live.contains(id.as_str()));
                    for mut frame in frames {
                        let id = frame["id"].as_str().ok_or_else(invalid)?;
                        if seen.contains(id) {
                            continue;
                        }
                        lookup(Kind::ServerRequest, "clarify")
                            .ok_or_else(invalid)?
                            .check_input(&frame["params"])
                            .map_err(|_| invalid())?;
                        seen.insert(id.into());
                        frame["jsonrpc"] = json!("2.0");
                        return Ok(Some(frame));
                    }
                }
            }
        }
        match host.next_outgoing(&self.actor) {
            Some(Outgoing::Event {
                session,
                sequence,
                name,
                payload,
            }) => self
                .publish(host, &session, sequence, &name, &payload)
                .map(Some),
            Some(Outgoing::Request {
                session,
                method,
                params,
                timeout_secs,
            }) => self
                .ask(host, &session, &method, &params, now, timeout_secs)
                .map(Some),
            None => Ok(None),
        }
    }
    pub fn receive(&mut self, host: &mut impl Handler, text: &str, now: u64) -> Option<Value> {
        let request = match parse(text) {
            Ok(v) => v,
            Err(err) => return Some(err),
        };
        self.expire(host, now);
        if request.get("method").is_none()
            && (request.get("result").is_some() || request.get("error").is_some())
        {
            if crate::gateway::session_server_requests::is_response_frame(&request) {
                if let Some(batch) = host.clarifications(&self.actor) {
                    if self.subscriptions.active(&batch.scope.session)
                        && host.owner(&self.actor, &batch.scope.session).is_ok()
                    {
                        let _ = batch.answer(&self.actor, &request);
                    }
                }
                return None;
            }
            if let Some(answer) = self.requests.resolve(&request, now) {
                if host.owns(&self.actor, &answer.session) {
                    host.answer(&self.actor, answer)
                }
            }
            return None;
        }
        Some(self.dispatch(host, &request))
    }
    pub fn dispatch(&mut self, host: &mut impl Handler, request: &Value) -> Value {
        let spec = match validate(request) {
            Ok(spec) => spec,
            Err(err) => return err,
        };
        let id = &request["id"];
        let method = request["method"].as_str().unwrap_or_default();
        let empty = json!({});
        let p = request.get("params").unwrap_or(&empty);
        if let Err(e) = self.actor.authorize("session:read", p) {
            return error(id, 4001, &e.reason);
        }
        if crate::gateway::session_prompt_history::history_method(method) {
            let reply = self.actor.dispatch(request, |name, params| {
                host.prompt_history(&self.actor, name, params)
            });
            if reply.get("error").is_some() {
                return reply;
            }
            return checked(spec, id, reply["result"].clone());
        }
        if crate::gateway::session_tui_ops::inspection_method(method) {
            return match host.inspect_session(&self.actor, method, p) {
                Ok(value) => checked(spec, id, value),
                Err(e) if e.reason == "unknown_method" => error(id, -32601, "unknown_method"),
                Err(e) => error(id, 4001, &e.reason),
            };
        }
        if method == "session.transcript" {
            return match host.stored_transcript(&self.actor, p) {
                Ok(page)
                    if page["session_id"] == p["session_id"]
                        && page["subagent_id"] == p["subagent_id"] =>
                {
                    checked(spec, id, page)
                }
                Ok(_) => error(id, -32603, "invalid_result"),
                Err(e) if e.reason == "unknown_method" => error(id, -32601, "unknown_method"),
                Err(e) => error(id, 4001, &e.reason),
            };
        }
        if method == "profiles.create" {
            for cap in ["session:create", "session:control"] {
                if let Err(e) = self.actor.authorize(cap, p) {
                    return error(id, 4001, &e.reason);
                }
            }
            return match host.create_profile(&self.actor, p) {
                Ok(value) => checked(spec, id, value),
                Err(e) => e.frame(id),
            };
        }
        if let Some(cap) = super::methods_profiles::capability(method) {
            if let Err(e) = self.actor.authorize(cap, p) {
                return error(id, 4001, &e.reason);
            }
            return match host.profile_editor(&self.actor, method, p) {
                Ok(result) => checked(spec, id, result),
                Err(e) => {
                    let (code, reason) = e.public();
                    error(id, code, reason)
                }
            };
        }
        if method == "browser.manage" {
            if let Err(e) = self
                .actor
                .authorize(super::methods_browser::capability(p), p)
            {
                return error(id, 4001, &e.reason);
            }
            return match host.browser_manage(&self.actor, p) {
                Ok(result) => checked(spec, id, result),
                Err(e) => {
                    let (code, reason) = e.public();
                    error(id, code, reason)
                }
            };
        }
        if let Some(cap) = super::methods_connectors::capability(method) {
            if let Err(e) = self.actor.authorize(cap, p) {
                return error(id, 4001, &e.reason);
            }
            return match host.connection_card(&self.actor, method, p) {
                Ok(value) => checked(spec, id, value),
                Err(failure) => {
                    let (code, reason) = failure.public();
                    error(id, code, reason)
                }
            };
        }
        if let Some(cap) = super::methods_connectors_account::capability(method) {
            if let Err(e) = self.actor.authorize(cap, p) {
                return error(id, 4001, &e.reason);
            }
            return match host.connector_account(&self.actor, method, p) {
                Ok(value) => checked(spec, id, value),
                Err(failure) => {
                    let (code, reason) = failure.public();
                    error(id, code, reason)
                }
            };
        }
        if let Some(cap) = super::mcp_rpc_helpers::capability(method) {
            if let Err(e) = self.actor.authorize(cap, p) {
                return error(id, 4001, &e.reason);
            }
            return match host.mcp_request(&self.actor, method, p) {
                Ok(value) => checked(spec, id, value),
                Err(failure) => {
                    let (code, reason) = failure.public();
                    error(id, code, reason)
                }
            };
        }
        if method == "session.mutate" && p["operation"] == "import" {
            if let Err(e) = self.actor.authorize("session:create", p) {
                return error(id, 4001, &e.reason);
            }
            if let Some(reply) = host.import_sessions(&self.actor, p) {
                return match reply {
                    Ok(v) => checked(spec, id, v),
                    Err(e) => error(id, 4001, &e.reason),
                };
            }
        }
        if let Some(sid) = p["session_id"].as_str() {
            let permitted = host.owns(&self.actor, sid)
                || (method == "session.mutate"
                    && p["operation"] == "delete"
                    && host.can_replay_delete(&self.actor, p));
            if !permitted {
                return error(id, 4001, "permission_denied");
            }
        }
        if matches!(method, "tools.list" | "toolsets.list")
            || (method == "tools.show" && p.get("session_id").is_none())
        {
            if let Some(result) = host.toolset_list(&self.actor, method, p) {
                return match result {
                    Ok(value) => checked(spec, id, value),
                    Err(e) => error(id, 4001, &e.reason),
                };
            }
        }
        let explicit = self.explicit_media();
        let media = p["session_id"].as_str().and_then(|sid| self.media.get(sid));
        let job_cap = crate::gateway::session_ancillary::job_capability(method);
        let result = match method {
            "subagent.roster" => host.work_roster(&self.actor, p),
            "ping" => Ok(json!({"pong":true})),
            "runtime.describe" => {
                self.described = true;
                Ok(self.description.clone())
            }
            "client.hello" => {
                let mut params = p.clone();
                params["replay_budget_bytes"] = json!(p["replay_budget_bytes"]
                    .as_u64()
                    .unwrap_or(4 << 20)
                    .min(4 << 20));
                session_hello::hello(&mut Handshake { link: self, host }, &params)
            }
            "client.activity" => session_hello::activity(&mut Handshake { link: self, host }, p),
            "client.capabilities" => {
                session_hello::capabilities(&mut Handshake { link: self, host }, p)
            }
            "session.control.read" | "session.control" if host.accepts(&self.actor, method) => {
                let cap = if method == "session.control.read" {
                    "session:read"
                } else {
                    "session:control"
                };
                self.actor
                    .session(p, cap)
                    .and_then(|_| host.call(&self.actor, method, p))
            }
            _ if job_cap.is_some() => job_cap
                .ok_or_else(crate::gateway::session_controls::invalid)
                .and_then(|cap| self.actor.session(p, cap))
                .and_then(|_| host.session_job(&self.actor, method, p)),
            "approval.pending" | "approval.received" => self
                .actor
                .session(p, "session:read")
                .and_then(|_| host.approval_replay(&self.actor, p, method == "approval.received")),
            "plugins.manage"
                if matches!(
                    p["action"].as_str(),
                    Some(
                        "settings"
                            | "toggle"
                            | "auto_update"
                            | "inspect"
                            | "install"
                            | "install_desktop"
                            | "remove_desktop"
                            | "check"
                            | "update"
                            | "update_all"
                            | "remove"
                    )
                ) =>
            {
                let cap = if matches!(p["action"].as_str(), Some("check" | "inspect"))
                    || (p["action"] == "auto_update" && p["enable"].is_null())
                {
                    "session:read"
                } else {
                    "session:control"
                };
                self.actor
                    .authorize(cap, p)
                    .and_then(|()| host.plugin_preferences(&self.actor, p))
            }
            "plugins.list" | "plugins.manage" | "plugins.catalog.lookup" => {
                host.plugin_query(&self.actor, method, p)
            }
            "tools.configure" => self.actor.authorize("session:control", p).and_then(|()| {
                if p.get("session_id").is_some() {
                    self.actor.session(p, "session:control")?;
                }
                host.configure_tools(&self.actor, p)
            }),
            "tools.show" if p.get("session_id").is_some() => {
                self.actor.session(p, "session:read").and_then(|_| {
                    host.session_tools(&self.actor, p).unwrap_or_else(|| {
                        Err(crate::gateway::session_contract::AuthorityRefusal::new(
                            "unknown_method",
                        ))
                    })
                })
            }
            "skills.reload" => self
                .actor
                .session(p, "session:control")
                .and_then(|_| host.reload_skills(&self.actor, p)),
            "reload.mcp" => self
                .actor
                .authorize("session:control", p)
                .and_then(|_| host.reload_mcp(&self.actor, p)),
            "session.events.stats" => Ok(self.replay.stats()),
            "session.events.since" => self.actor.session(p, "session:read").and_then(|sid| {
                let seen = p["last_sequence"]
                    .as_u64()
                    .or_else(|| p["last_seen"].as_u64())
                    .unwrap_or(0);
                Handshake { link: self, host }.events_since(
                    None,
                    sid,
                    seen,
                    p["replay_epoch"].as_str(),
                    p["max_bytes"].as_u64().and_then(|v| v.try_into().ok()),
                )
            }),
            "session.detach" => self.actor.session(p, "session:read").map(|sid| {
                let sub = &p["subscription_id"];
                let detached = self.subscriptions.detach(sid, sub);
                if detached {
                    self.actor.detach(sid);
                    self.pdf.remove(sid);
                    self.media.remove(sid);
                    self.side.remove(sid);
                    self.delivered_batches.remove(sid);
                    self.requests.cancel(sid);
                }
                json!({"session_id":sid,"subscription_id":sub,"detached":detached})
            }),
            "config.get" | "config.set" if p.get("session_id").is_none() => {
                let cap = if method == "config.set" {
                    "session:control"
                } else {
                    "session:read"
                };
                self.actor
                    .authorize(cap, p)
                    .and_then(|()| host.profile_preference(&self.actor, method, p))
            }
            "image.attach" | "media.attach" | "image.attach_bytes" | "media.attach_bytes"
            | "image.detach"
                if media.is_some() =>
            {
                media
                    .ok_or_else(denied)
                    .and_then(|m| m.attach(&mut self.actor, method, p, explicit))
            }
            "pdf.attach" => {
                let sid = match self.actor.session(p, "session:submit") {
                    Ok(sid) => sid,
                    Err(e) => return error(id, 4001, &e.reason),
                };
                if media.is_none()
                    && legacy_fallback_allowed(&self.actor, method)
                    && host.accepts(&self.actor, method)
                {
                    return match host.call(&self.actor, method, p) {
                        Ok(value) => checked(spec, id, value),
                        Err(e) => error(id, 4001, &e.reason),
                    };
                }
                let outcome = self
                    .pdf
                    .get(sid)
                    .zip(media)
                    .ok_or(super::methods_prompt::PdfError::Unavailable)
                    .and_then(|(provider, store)| {
                        provider.attach(&mut self.actor, store, p, explicit)
                    });
                match outcome {
                    Ok(value) => Ok(value),
                    Err(e) => return error(id, e.code(), e.message()),
                }
            }
            "prompt.background" | "prompt.btw" => {
                self.actor.session(p, "session:submit").and_then(|sid| {
                    self.side.get_mut(sid).ok_or_else(denied)?.enqueue(
                        &self.actor,
                        media,
                        method,
                        p,
                    )
                })
            }
            "session.steer" if !p["attachments"].is_null() => {
                self.actor.session(p, "session:control").and_then(|_| {
                    let prepared = media.ok_or_else(denied)?.prepare(&self.actor, p)?;
                    host.call(&self.actor, method, &prepared)
                })
            }
            "prompt.replace_queued" if media.is_some() && !p["attachments"].is_null() => {
                self.actor.session(p, "session:control").and_then(|_| {
                    let prepared = media.ok_or_else(denied)?.prepare(&self.actor, p)?;
                    host.call(&self.actor, method, &prepared)
                })
            }
            "prompt.submit" if media.is_some() => {
                let mut malformed = false;
                let receipt = self.actor.submit_with_media(p, explicit, |actor, params| {
                    let prepared = media.ok_or_else(denied)?.prepare(actor, params)?;
                    let value = host.call(actor, method, &prepared)?;
                    if spec.check_output(&value).is_err()
                        || (value["voice_stopped"] != true
                            && (value["ref"]["session_id"] != p["session_id"]
                                || value["ref"]["profile_id"] != actor.profile()))
                    {
                        malformed = true;
                        return Err(invalid());
                    }
                    Ok(value)
                });
                if malformed {
                    return error(id, -32603, "invalid_result");
                }
                receipt
            }
            _ if (spec.kind == Kind::Canonical
                || session_group_controls::method_spec(method).is_some())
                && !matches!(method, "session.most_recent" | "session.active_list") =>
            {
                let response = self
                    .actor
                    .dispatch(request, |name, p| host.call(&self.actor, name, p));
                if response.get("error").is_some() {
                    return response;
                }
                let mut response = response;
                Ok(response["result"].take())
            }
            _ if legacy_fallback_allowed(&self.actor, method)
                && host.accepts(&self.actor, method) =>
            {
                host.call(&self.actor, method, p)
            }
            _ => return error(id, -32601, "unknown_method"),
        };
        let result = match result {
            Ok(value) => value,
            Err(e)
                if method == "plugins.manage"
                    && matches!(
                        p["action"].as_str(),
                        Some("install" | "install_desktop" | "remove_desktop")
                    )
                    && matches!(
                        e.reason.as_str(),
                        "exists" | "source_moved" | "plugin_operation_failed" | "paired_desktop"
                    ) =>
            {
                return error(id, 5026, &e.reason)
            }
            Err(e) => return error(id, 4001, &e.reason),
        };
        let response = checked(spec, id, result);
        if matches!(method, "session.create" | "session.resume") && response.get("result").is_some()
        {
            if let Err(e) = self.adopt(host, &response["result"]) {
                return error(id, 4001, &e.reason);
            }
        }
        response
    }
    fn adopt(&mut self, host: &impl Handler, snapshot: &Value) -> ControlResult<()> {
        let sid = snapshot["session_id"].as_str().ok_or_else(invalid)?;
        let sub = &snapshot["subscription_id"];
        let cursor = snapshot["last_sequence"].as_u64().ok_or_else(invalid)?;
        host.owner(&self.actor, sid)?;
        let generation = snapshot["execution_generation"]
            .as_u64()
            .unwrap_or_default();
        if self
            .side
            .get(sid)
            .is_some_and(|q| generation < q.generation())
        {
            return Err(invalid());
        }
        if sub.as_str().is_none_or(str::is_empty)
            || snapshot["info"]["profile_id"]
                .as_str()
                .is_some_and(|v| v != self.actor.profile())
            || snapshot["replay_epoch"] != self.replay.epoch()
            || snapshot["authority_epoch"] != self.description["authority_epoch"]
            || !self.subscriptions.register(sid, sub)
        {
            return Err(denied());
        }
        if let Some(queue) = self.side.get_mut(sid) {
            queue.advance(generation)?;
        }
        self.actor.attach(sid, cursor, |_, _, _| true)
    }
    pub fn publish(
        &mut self,
        host: &impl Handler,
        sid: &str,
        seq: u64,
        event: &str,
        payload: &Value,
    ) -> ControlResult {
        self.actor
            .session(&json!({"session_id":sid}), "session:read")?;
        host.owner(&self.actor, sid)?;
        lookup(Kind::Event, event)
            .ok_or_else(invalid)?
            .check_input(payload)
            .map_err(|_| invalid())?;
        if !payload.is_object() || payload.get("session_id").is_some_and(|v| v != sid) {
            return Err(invalid());
        }
        self.actor.advance_cursor(sid, seq)?;
        let frame = self
            .replay
            .record(sid, seq, event, payload)
            .map_err(|_| invalid())?;
        Ok(json!({"jsonrpc":"2.0","method":"event","params":frame}))
    }
    pub fn ask(
        &mut self,
        host: &impl Handler,
        sid: &str,
        method: &str,
        params: &Value,
        now: u64,
        timeout: u64,
    ) -> ControlResult {
        if !self.declaration.server_requests {
            return Err(denied());
        }
        self.actor
            .session(&json!({"session_id":sid}), "session:respond")?;
        host.owner(&self.actor, sid)?;
        self.requests
            .send(sid, method, params, now, timeout)
            .map_err(|_| invalid())
    }
}
