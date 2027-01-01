//! Owner-loop prompt table. A response resolves only the displayed choice
//! for the attached session, generation and prompt ID.
use super::session_controls::{fields, invalid, text, AuthorityConnection, ControlResult};
use crate::{approval::gate::Choice, persistence::core::errors::AuthorityRefusal};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
pub enum Response<'a> {
    Approval(Choice, Option<Vec<i64>>),
    Clarify(Option<&'a str>),
}
use crate::{
    approval::{
        gate::{GatewayQueue, Settlement},
        notify_lease::NotifyLease,
    },
    gateway::approval_actor::Authority,
};
use std::sync::mpsc::Receiver;
pub struct GatewayRequest<'a> {
    pub route: &'a str,
    pub data: &'a Value,
    pub authority: Authority,
    pub lease: Option<&'a NotifyLease>,
    pub timeout: Option<f64>,
}
pub struct PendingControls {
    queue: GatewayQueue,
    order: Vec<String>,
    session: String,
    generation: i64,
    pending: BTreeMap<String, Value>,
    restored: BTreeMap<String, (i64, Option<f64>)>,
    events: Vec<Value>,
    used: BTreeSet<String>,
}
impl PendingControls {
    pub fn new(session: &str, generation: i64) -> ControlResult<Self> {
        if session.trim().is_empty() || generation < 1 {
            return Err(invalid());
        }
        Ok(Self {
            queue: GatewayQueue::default(),
            order: vec![],
            session: session.into(),
            generation,
            pending: BTreeMap::new(),
            restored: BTreeMap::new(),
            events: vec![],
            used: BTreeSet::new(),
        })
    }
    fn publish(&mut self, kind: &str, payload: &Value) {
        self.events
            .push(json!({"session_id":self.session,"type":kind,"payload":payload}))
    }
    pub fn session(&self) -> &str {
        &self.session
    }
    pub fn generation(&self) -> i64 {
        self.generation
    }
    pub fn take_events(&mut self) -> Vec<Value> {
        std::mem::take(&mut self.events)
    }
    fn insert(&mut self, mut prompt: Value, timeout: Option<f64>, now: f64) -> ControlResult {
        let id = text(&prompt["prompt_id"])?.to_owned();
        if self.used.contains(&id) || self.restored.contains_key(&id) || !now.is_finite() {
            return Err(invalid());
        }
        if let Some(seconds) = timeout {
            if seconds <= 0.0 || !(now + seconds).is_finite() || now + seconds <= now {
                return Err(invalid());
            }
            prompt["timeout_s"] = json!(seconds);
            prompt["created_at"] = json!(now);
            prompt["deadline_at"] = json!(now + seconds);
        }
        prompt["execution_generation"] = json!(self.generation);
        let event = format!("{}.request", text(&prompt["kind"])?);
        self.publish(&event, &prompt);
        self.used.insert(id.clone());
        self.order.push(id.clone());
        self.pending.insert(id, prompt.clone());
        Ok(prompt)
    }
    /// Only a trusted owner may supply the route, authority and dispatch lease.
    /// Nothing from the raw command is copied into the decision queue.
    pub fn register_gateway(
        &mut self,
        request: GatewayRequest<'_>,
        now: f64,
        redact: impl Fn(&Value) -> Value,
    ) -> ControlResult<Receiver<Settlement>> {
        let GatewayRequest {
            route,
            data,
            authority,
            lease,
            timeout,
        } = request;
        if route.trim().is_empty()
            || lease.is_some_and(|l| l.session_key() != route || !l.deliverable())
        {
            return Err(super::session_controls::denied());
        }
        self.queue.tick(now).map_err(AuthorityRefusal::new)?;
        let shown = self.register(data, timeout, now, redact)?;
        Ok(self.queue.enqueue(route, &shown, authority, lease))
    }
    /// Run native operations on the same serialized owner lane as RPC answers.
    pub fn gateway_queue(&mut self, now: f64) -> ControlResult<&mut GatewayQueue> {
        self.queue.tick(now).map_err(AuthorityRefusal::new)?;
        Ok(&mut self.queue)
    }
    fn active(&self, id: &str, external: &impl Fn(&str) -> bool) -> bool {
        if self.queue.owns(id) {
            self.queue.route(id).is_some()
        } else {
            external(id)
        }
    }
    /// Replay only public fields of currently live approvals. A receipt
    /// acknowledges delivery and never consumes or grants a request.
    pub fn replay_approvals(
        &mut self,
        c: &AuthorityConnection,
        p: &Value,
        ack: bool,
        now: f64,
        external: impl Fn(&str) -> bool,
    ) -> ControlResult {
        if c.session(p, "session:read")? != self.session {
            return Err(super::session_controls::denied());
        }
        if ack {
            fields(p, &["session_id", "profile", "request_id"])?;
            text(&p["request_id"])?;
        } else {
            fields(p, &["session_id", "profile"])?;
        }
        self.queue.tick(now).map_err(AuthorityRefusal::new)?;
        let mut views = vec![];
        let mut received = false;
        for id in self.order.clone() {
            let Some(v) = self.pending.get(&id).filter(|v| v["kind"] == "approval") else {
                continue;
            };
            if ack && p["request_id"] != id {
                continue;
            }
            if !self.active(&id, &external) || v["deadline_at"].as_f64().is_some_and(|d| now >= d) {
                self.settle(&id);
                continue;
            }
            if ack {
                received = true;
                break;
            }
            views.push(super::session_ancillary::approval_view(v))
        }
        Ok(if ack {
            json!({"acknowledged":received})
        } else {
            json!({"approvals":views})
        })
    }

    /// Redaction is supplied by the local approval boundary for every field
    /// displayed, including effects, diffs, job summaries and machine facts.
    pub fn register(
        &mut self,
        data: &Value,
        timeout: Option<f64>,
        now: f64,
        redact: impl Fn(&Value) -> Value,
    ) -> ControlResult {
        let id = text(&data["request_id"])?;
        let mut choices = vec!["once", "deny"];
        if data.get("edit").is_none()
            && data
                .get("smart_denied")
                .is_none_or(|x| x.as_bool() == Some(false))
        {
            if data
                .get("allow_session")
                .is_none_or(|v| v.as_bool() == Some(true))
            {
                choices.push("session")
            }
            if data
                .get("allow_permanent")
                .is_none_or(|v| v.as_bool() == Some(true))
            {
                choices.push("always")
            }
        }
        let mut p = json!({"kind":"approval","prompt_id":id,"choices":choices});
        for key in [
            "command",
            "description",
            "why",
            "runs_on",
            "boundary",
            "effect",
            "file_diff",
            "edit",
        ] {
            if let Some(value) = data.get(key) {
                p[key] = redact(value)
            }
        }
        if let Some(kind) = data["kind"].as_str().filter(|&s| s != "command") {
            p["approval_kind"] = json!(kind)
        }
        if crate::approval::schedule_card::is_optional_card(data)
            || data["optional"] == true
            || (data["kind"] == "schedule" && choices.contains(&"session"))
        {
            p["optional"] = json!(true)
        }
        if let Some(jobs) = data.get("jobs") {
            let mut shown = vec![];
            let mut seen = BTreeSet::new();
            for job in jobs.as_array().ok_or_else(invalid)? {
                let index = job["index"].as_i64().ok_or_else(invalid)?;
                if index < 1 || !seen.insert(index) {
                    return Err(invalid());
                }
                let mut item = json!({"index":index});
                for key in ["name", "summary"] {
                    if let Some(v) = job.get(key) {
                        let value = redact(v);
                        if !value.is_string() {
                            return Err(invalid());
                        }
                        item[key] = value;
                    }
                }
                shown.push(item)
            }
            if !shown.is_empty() {
                p["jobs"] = Value::Array(shown)
            }
        }
        self.insert(p, timeout, now)
    }
    pub fn register_clarify(
        &mut self,
        entry: &Value,
        timeout: Option<f64>,
        now: f64,
        redact: impl Fn(&str) -> String,
    ) -> ControlResult {
        if (!entry["choices"].is_null() && !entry["choices"].is_array())
            || (!entry["multi_select"].is_null() && !entry["multi_select"].is_boolean())
        {
            return Err(invalid());
        }
        let mut choices = vec![];
        for choice in entry["choices"].as_array().into_iter().flatten() {
            choices.push(redact(text(choice)?))
        }
        let prompt = json!({"kind":"clarify","prompt_id":text(&entry["clarify_id"])?,"question":redact(text(&entry["question"])?),
            "choices":choices,"multi_select":entry["multi_select"]==true});
        self.insert(prompt, timeout, now)
    }
    pub fn note_restored(&mut self, id: &str) {
        if !id.trim().is_empty() && !self.used.contains(id) {
            self.restored
                .entry(id.into())
                .or_insert((self.generation, None));
        }
    }
    /// Restore only questions vouched for by the owner. A repeated resume
    /// may shorten a deadline but cannot extend it or rebind the prompt.
    pub fn restore_question(&mut self, row: &Value, now: f64) -> bool {
        if !now.is_finite() || row["kind"] != "clarify" || row["restored"] != true {
            return false;
        }
        let Some(id) = row["prompt_id"].as_str().filter(|s| !s.trim().is_empty()) else {
            return false;
        };
        let Some(g) = row["execution_generation"]
            .as_i64()
            .filter(|g| *g > 0 && *g <= self.generation)
        else {
            return false;
        };
        let mut deadline = match &row["deadline_at"] {
            Value::Null => None,
            t => {
                let Some(d) = t.as_f64() else { return false };
                Some(d)
            }
        };
        if self.used.contains(id) {
            return false;
        }
        if let Some((previous, until)) = self.restored.get(id) {
            if *previous != g {
                return false;
            }
            if let Some(old) = until {
                deadline = Some(deadline.map_or(*old, |d| d.min(*old)))
            }
        }
        self.restored.insert(id.into(), (g, deadline));
        if deadline.is_some_and(|d| now >= d) {
            self.settle_restored(g, Some(id));
            return false;
        }
        true
    }
    pub fn restored_window(&self, id: &str) -> Option<(i64, Option<f64>)> {
        self.restored.get(id).copied()
    }
    pub fn settle_restored(&mut self, generation: i64, id: Option<&str>) {
        let keys: Vec<_> = self
            .restored
            .iter()
            .filter(|(k, (g, _))| *g == generation && id.is_none_or(|s| s == *k))
            .map(|(k, _)| k.clone())
            .collect();
        for key in keys {
            self.restored.remove(&key);
            self.used.insert(key.clone());
            self.publish(
                "clarify.settled",
                &json!({"prompt_id":key,"execution_generation":generation}),
            );
        }
    }
    fn settle(&mut self, id: &str) {
        if let Some(p) = self.pending.remove(id) {
            self.order.retain(|s| s != id);
            let event = if p["kind"] == "approval" {
                "approval.settled"
            } else {
                "clarify.settled"
            };
            self.publish(
                event,
                &json!({"prompt_id":id,"execution_generation":self.generation}),
            )
        }
    }
    pub fn advance(&mut self, generation: i64) -> ControlResult<()> {
        if generation <= self.generation {
            return Err(AuthorityRefusal::new("stale_generation"));
        }
        for id in self.pending.keys().cloned().collect::<Vec<_>>() {
            self.settle(&id)
        }
        let generations: BTreeSet<_> = self.restored.values().map(|(g, _)| *g).collect();
        for g in generations {
            self.settle_restored(g, None);
        }
        self.queue = GatewayQueue::default();
        self.used.clear();
        self.generation = generation;
        Ok(())
    }
    pub fn snapshot(
        &mut self,
        now: f64,
        active: impl Fn(&str) -> bool,
    ) -> ControlResult<Vec<Value>> {
        if !now.is_finite() {
            return Err(invalid());
        }
        let mut out = Vec::new();
        if !self.queue.is_empty() {
            self.queue.tick(now).map_err(AuthorityRefusal::new)?;
        }
        for id in self.order.clone() {
            let Some(mut p) = self.pending.get(&id).cloned() else {
                continue;
            };
            if !self.active(&id, &active) || p["deadline_at"].as_f64().is_some_and(|t| now >= t) {
                self.settle(&id);
                continue;
            }
            if let Some(t) = p["deadline_at"].as_f64() {
                p["remaining_s"] = json!((t - now).max(0.0))
            }
            out.push(p)
        }
        Ok(out)
    }
    pub fn waiting_kinds(
        &self,
        now: f64,
        active: impl Fn(&str) -> bool,
    ) -> ControlResult<BTreeSet<String>> {
        if !now.is_finite() {
            return Err(invalid());
        }
        // A presence poll must not publish a settlement or remove a prompt.
        Ok(self
            .pending
            .iter()
            .filter(|(id, p)| {
                self.active(id, &active) && p["deadline_at"].as_f64().is_none_or(|t| now < t)
            })
            .filter_map(|(_, p)| p["kind"].as_str().map(str::to_owned))
            .collect())
    }
    /// Resolve through the existing authority. The resolver rechecks pending
    /// state and atomically applies or refuses the exact operation.
    pub fn respond(
        &mut self,
        c: &AuthorityConnection,
        kind: &str,
        p: &Value,
        now: f64,
        resolve: impl FnOnce(&str, &str, i64, &str, Response<'_>) -> ControlResult<bool>,
    ) -> ControlResult {
        let cap = match kind {
            "approval" => {
                fields(
                    p,
                    &[
                        "profile",
                        "session_id",
                        "execution_generation",
                        "prompt_id",
                        "choice",
                        "include",
                    ],
                )?;
                "session:approve"
            }
            "clarify" => {
                fields(
                    p,
                    &[
                        "profile",
                        "session_id",
                        "execution_generation",
                        "prompt_id",
                        "answer",
                    ],
                )?;
                "session:respond"
            }
            _ => return Err(invalid()),
        };
        if c.session(p, cap)? != self.session
            || p["execution_generation"].as_i64() != Some(self.generation)
        {
            return Err(AuthorityRefusal::new("stale_generation"));
        }
        let id = text(&p["prompt_id"])?;
        self.snapshot(now, |_| true)?;
        let Some(prompt) = self.pending.get(id) else {
            return Ok(json!({"status":"already_resolved","prompt_id":id}));
        };
        if prompt["kind"] != kind {
            return Err(invalid());
        }
        let answer = if kind == "clarify" {
            let a = p["answer"].as_str().ok_or_else(invalid)?;
            if a.chars().count() > 16384 {
                return Err(invalid());
            }
            Response::Clarify((!a.trim().is_empty()).then_some(a))
        } else {
            let word = text(&p["choice"])?;
            if !prompt["choices"]
                .as_array()
                .is_some_and(|items| items.iter().any(|s| s == word))
            {
                return Err(invalid());
            }
            let choice = match word {
                "once" => Choice::Once,
                "session" => Choice::Session,
                "always" => Choice::Always,
                "deny" => Choice::Deny,
                _ => return Err(invalid()),
            };
            let jobs = prompt["jobs"].as_array();
            let include = if let Some(indices) = p.get("include") {
                let jobs = jobs.ok_or_else(invalid)?;
                let mut selected = BTreeSet::new();
                for i in indices.as_array().ok_or_else(invalid)? {
                    let n = i.as_i64().ok_or_else(invalid)?;
                    if !jobs.iter().any(|job| job["index"] == n) {
                        return Err(invalid());
                    }
                    selected.insert(n);
                }
                if selected.is_empty() {
                    return Err(invalid());
                }
                Some(selected.into_iter().collect())
            } else if jobs.is_some() && choice != Choice::Deny {
                return Err(invalid());
            } else {
                None
            };
            Response::Approval(choice, include)
        };
        let resolved = if self.queue.owns(id) {
            let Response::Approval(choice, include) = answer else {
                return Err(invalid());
            };
            self.queue
                .answer_viewer(id, choice, include.as_deref())
                .map_err(AuthorityRefusal::new)?
        } else {
            resolve(c.subject(), &self.session, self.generation, id, answer)?
        };
        self.settle(id);
        Ok(json!({"status":if resolved{"resolved"}else{"already_resolved"},"prompt_id":id}))
    }
}

crate::native::inputs::fields! {
    Response {
        choice,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        allow_permanent => true,
        allow_session => true,
        boundary,
        command => "",
        description => "",
        effect,
        file_diff,
        jobs,
        kind,
        optional,
        runs_on,
        smart_denied => false,
        why,
    }
}

crate::native::inputs::required! {
    Data {
        boundary,
        edit,
        file_diff,
        kind,
        request_id,
        runs_on,
        why,
    }
    Job {
        index_field ["index"],
        name,
    }
    Prompt {
        choices,
        deadline_at,
        execution_generation,
        kind,
    }
    Response {
        answer,
        choice,
        include,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Data {
        edit ["edit"],
    }
    Response {
        include ["include"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Prompt {
        deadline_at,
        jobs,
    }
}

crate::native::inputs::assign! {
    Prompt {
        set_approval_kind ["approval_kind"],
        set_boundary ["boundary"],
        set_choices ["choices"],
        set_edit ["edit"],
        set_effect ["effect"],
        set_file_diff ["file_diff"],
        set_jobs ["jobs"],
        set_optional ["optional"] => true,
        set_remaining_s ["remaining_s"],
        set_runs_on ["runs_on"],
        set_timeout_s ["timeout_s"],
        set_why ["why"],
    }
}

crate::native::inputs::checks! {
    Data {
        has_file_diff ["file_diff"] truthy,
        has_jobs ["jobs"] truthy,
        has_kind ["kind"] truthy,
        has_why ["why"] truthy,
        kind_is_schedule ["kind"] eq => "schedule",
    }
    Prompt {
        deadline_at_is_not_null ["deadline_at"] ne => null,
        has_jobs ["jobs"] truthy,
    }
    Response {
        choice_is_not_deny ["choice"] ne => "deny",
    }
}
