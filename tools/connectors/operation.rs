use super::contract::{allowed, resolves, Actor, SettleReason, TargetState, KINDS};
use serde_json::{json, Value};
pub const OPERATION_DEADLINE_SECONDS: f64 = 600.0;
#[derive(Clone)]
pub struct Target {
    pub name: String,
    pub kind: String,
    pub action: String,
    state: TargetState,
    pub detail: String,
    pub instructions: String,
    pub connection_id: Option<String>,
    pub attempt: Option<String>,
    pub alias: Option<String>,
    pub repair_id: Option<String>,
    pub phase: Option<String>,
    pub tools: Vec<String>,
    pub server_instructions: String,
    pub required_env: Vec<String>,
}
impl Target {
    pub fn new(name: &str, kind: &str, action: &str) -> Self {
        Self {
            name: name.into(),
            kind: kind.into(),
            action: action.into(),
            state: TargetState::Pending,
            detail: String::new(),
            instructions: String::new(),
            connection_id: None,
            attempt: None,
            alias: None,
            repair_id: None,
            phase: None,
            tools: vec![],
            server_instructions: String::new(),
            required_env: vec![],
        }
    }
    pub fn state(&self) -> TargetState {
        self.state
    }
    pub fn resolved(&self) -> bool {
        resolves(&self.kind, self.state)
    }
    pub fn snapshot(&self) -> Value {
        let mut v = json!({"name":self.name,"kind":self.kind,"action":self.action,"state":self.state.as_str(),"resolved":self.resolved()});
        for (key, s) in [
            ("detail", Some(&self.detail)),
            ("instructions", Some(&self.instructions)),
            ("connection_id", self.connection_id.as_ref()),
            ("attempt", self.attempt.as_ref()),
            ("alias", self.alias.as_ref()),
            ("server_instructions", Some(&self.server_instructions)),
        ] {
            if let Some(s) = s.filter(|s| !s.is_empty()) {
                v[key] = json!(s);
            }
        }
        if self.state == TargetState::Initiated && self.phase.is_some() {
            v["phase"] = json!(self.phase);
        }
        if !self.tools.is_empty() {
            v["tools"] = json!(self.tools);
        }
        if !self.required_env.is_empty() {
            v["required_env"] = Value::Array(
                self.required_env
                    .iter()
                    .map(|k| json!({"name":k}))
                    .collect(),
            );
        }
        v
    }
}
pub struct ConnectionOperation {
    targets: Vec<Target>,
    op_id: String,
    session_key: String,
    profile_key: String,
    tool_call_id: Option<String>,
    deadline_at: f64,
    settled_at: Option<f64>,
    settled_by: Option<SettleReason>,
    seq: u64,
    pub on_change: Option<fn(Option<&Value>, &Value)>,
}
impl ConnectionOperation {
    pub fn new(
        op_id: &str,
        targets: Vec<Target>,
        session: &str,
        profile: &str,
        now: f64,
    ) -> Result<Self, &'static str> {
        if op_id.trim().is_empty() || !now.is_finite() || now + OPERATION_DEADLINE_SECONDS <= now {
            return Err("invalid operation");
        }
        let mut seen = std::collections::BTreeSet::new();
        for t in &targets {
            if !KINDS.contains(&t.kind.as_str())
                || t.name.trim().is_empty()
                || !seen.insert(t.name.as_str())
            {
                return Err("unknown kind or ambiguous target");
            }
        }
        Ok(Self {
            targets,
            op_id: op_id.into(),
            session_key: session.into(),
            profile_key: profile.into(),
            tool_call_id: None,
            deadline_at: now + OPERATION_DEADLINE_SECONDS,
            settled_at: None,
            settled_by: None,
            seq: 0,
            on_change: None,
        })
    }
    pub fn id(&self) -> &str {
        &self.op_id
    }
    pub fn session(&self) -> &str {
        &self.session_key
    }
    pub fn profile(&self) -> &str {
        &self.profile_key
    }
    pub fn bind_call(&mut self, call: &str) -> Result<(), &'static str> {
        if self.seq > 0 || self.tool_call_id.is_some() || call.is_empty() {
            return Err("invalid call binding");
        }
        self.tool_call_id = Some(call.into());
        Ok(())
    }
    pub fn target(&self, name: &str) -> Option<&Target> {
        self.targets.iter().find(|t| t.name == name)
    }
    pub fn targets(&self) -> &[Target] {
        &self.targets
    }
    pub fn all_resolved(&self) -> bool {
        !self.targets.is_empty() && self.targets.iter().all(Target::resolved)
    }
    pub fn settled(&self) -> bool {
        self.settled_at.is_some()
    }
    pub fn settled_by(&self) -> Option<SettleReason> {
        self.settled_by
    }
    pub fn remaining_seconds(&self, now: f64) -> f64 {
        (self.deadline_at - now).max(0.0)
    }
    fn bump(&mut self, change: Option<&Value>) {
        self.seq += 1;
        if let Some(notify) = self.on_change {
            notify(change, &self.snapshot());
        }
    }
    fn mutable(&mut self, name: &str) -> Result<&mut Target, &'static str> {
        if self.settled() {
            return Err("operation already settled");
        }
        self.targets
            .iter_mut()
            .find(|t| t.name == name)
            .ok_or("unknown target")
    }
    pub fn transition(
        &mut self,
        name: &str,
        to: TargetState,
        actor: Actor,
        detail: Option<&str>,
    ) -> Result<Option<Value>, &'static str> {
        let t = self.mutable(name)?;
        let old = t.state;
        if old == to {
            return Ok(None);
        }
        if allowed(&t.kind, old, to) != Some(actor) {
            return Err("illegal connector transition");
        }
        t.state = to;
        if let Some(d) = detail {
            t.detail = d.into();
        }
        let change = json!({"target":name,"from":old.as_str(),"to":to.as_str(),"actor":actor.as_str(),"detail":t.detail});
        self.bump(Some(&change));
        Ok(Some(change))
    }
    pub fn refresh(
        &mut self,
        name: &str,
        actor: Actor,
        detail: &str,
        phase: Option<&str>,
    ) -> Result<(), &'static str> {
        let t = self.mutable(name)?;
        t.detail = detail.into();
        t.phase = phase.map(String::from);
        let change = json!({"target":name,"from":t.state.as_str(),"to":t.state.as_str(),"actor":actor.as_str(),"detail":detail});
        self.bump(Some(&change));
        Ok(())
    }
    pub fn settle(&mut self, by: SettleReason, now: f64) -> bool {
        if self.settled() || !now.is_finite() {
            return false;
        }
        self.settled_at = Some(now);
        self.settled_by = Some(by);
        for t in &mut self.targets {
            if !t.resolved() {
                t.state = TargetState::NotConnected;
            }
        }
        self.bump(None);
        true
    }
    pub fn fail(&mut self, detail: &str, now: f64) {
        if !self.settled() && now.is_finite() {
            for t in &mut self.targets {
                if !t.resolved() {
                    t.detail = detail.into();
                }
            }
            self.settle(SettleReason::Interrupt, now);
        }
    }
    pub fn settle_if_all_resolved(&mut self, now: f64) -> bool {
        self.all_resolved() && self.settle(SettleReason::AllResolved, now)
    }
    pub fn snapshot(&self) -> Value {
        json!({"op_id":self.op_id,"seq":self.seq,"deadline_at":self.deadline_at,"settled_at":self.settled_at,
            "settled_by":self.settled_by.map(SettleReason::as_str),"targets":self.targets.iter().map(Target::snapshot).collect::<Vec<_>>()})
    }
    pub fn result(&self, listing: impl Fn(&[String], usize) -> String) -> Value {
        let mut v = self.snapshot();
        let mut targets = Vec::new();
        for target in &self.targets {
            let mut t = target.snapshot();
            if let Some(o) = t.as_object_mut() {
                o.remove("connection_id");
                o.remove("resolved");
                if self.settled() {
                    o.remove("instructions");
                    if target.server_instructions.chars().count() > 2000 {
                        o.insert(
                            "server_instructions".into(),
                            json!(
                                target
                                    .server_instructions
                                    .chars()
                                    .take(2000)
                                    .collect::<String>()
                                    + "…"
                            ),
                        );
                    }
                    if target.kind == "mcp" && !target.tools.is_empty() {
                        o.remove("tools");
                        o.insert("tool_count".into(), json!(target.tools.len()));
                        let text = listing(&target.tools, 1500);
                        if !text.is_empty() {
                            o.insert("tools_listing".into(), json!(text));
                        }
                    }
                }
            }
            targets.push(t);
        }
        v["targets"] = Value::Array(targets);
        v
    }
    pub fn request_payload(&self) -> Value {
        let mut v = json!({"op_id":self.op_id,"seq":self.seq,"deadline_at":self.deadline_at,"timeout_seconds":OPERATION_DEADLINE_SECONDS,
            "targets":self.targets.iter().map(Target::snapshot).collect::<Vec<_>>()});
        if let Some(id) = &self.tool_call_id {
            v["tool_call_id"] = json!(id);
        }
        v
    }
}
crate::native::failure::named! {
    IllegalTransition: ["ValueError", "Exception"],
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        settled_at,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Target {
        kind,
        server_instructions,
    }
}

crate::native::inputs::required! {
    Change {
        from_field ["from"],
    }
    Result {
        targets,
    }
}

crate::native::inputs::edits! {
    Target {
        pop_connection_id remove ["connection_id"] => null,
        pop_instructions remove ["instructions"] => null,
        pop_launch remove ["launch"] => null,
        pop_resolved remove ["resolved"] => null,
        pop_tools remove ["tools"] => null,
    }
}

crate::native::inputs::assign! {
    Change {
        set_detail ["detail"],
    }
    Out {
        set_alias ["alias"],
        set_attempt ["attempt"],
        set_connect_url ["connect_url"],
        set_connection_id ["connection_id"],
        set_detail ["detail"],
        set_instructions ["instructions"],
        set_launch ["launch"],
        set_phase ["phase"],
        set_required_env ["required_env"],
    }
    Payload {
        set_tool_call_id ["tool_call_id"],
    }
    Target {
        set_server_instructions ["server_instructions"],
        set_tool_count ["tool_count"],
        set_tools_listing ["tools_listing"],
    }
}

crate::native::inputs::checks! {
    Result {
        settled_at_is_null ["settled_at"] eq => null,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn frozen_after_settlement() {
        let mut op = ConnectionOperation::new(
            "id",
            vec![Target::new("a", "connector", "connect")],
            "s",
            "p",
            5.0,
        )
        .unwrap();
        assert!(op
            .transition("a", TargetState::Connected, Actor::User, None)
            .is_err());
        assert!(op.settle(SettleReason::Deadline, 605.0));
        let v = op.snapshot();
        assert_eq!(v["targets"][0]["state"], "not_connected");
        assert!(!op.settle(SettleReason::Continue, 606.0));
        assert!(op.refresh("a", Actor::User, "changed", None).is_err());
        assert_eq!(op.snapshot(), v);
    }
}
