//! One explicitly dispatched turn. A claimed turn is returned only before execution.
use super::{
    session_contract::{AuthorityRefusal, SessionResult},
    session_queue_batch::Compiled,
};
use crate::persistence::{
    authority::admissions::{AdmissionRecord, Settlement},
    conversation::sessions::SessionRepository,
    core::identity::SessionId,
};
use serde_json::{json, Value};
use std::collections::VecDeque;

pub enum TurnResult {
    /// The worker positively confirmed no handoff or side effect.
    NotStarted,
    /// The worker may have executed. Never schedule the same input again.
    Unknown,
    Finished {
        outcome: Settlement,
        response: String,
        result: Option<Value>,
    },
}
pub struct Turn<'a> {
    pub row: &'a AdmissionRecord,
    pub compiled: &'a Compiled,
    pub epoch: i64,
    pub generation: i64,
}
impl Turn<'_> {
    pub fn execute(&self, run: impl FnOnce(&Self) -> TurnResult) -> TurnResult {
        let row = json!({"admission_id":self.row.admission_id,"generation":self.generation,
            "session_id":self.row.target_session_id,"payload":self.compiled.payload});
        super::session_finite::execute_finite_admission(&row, |_, _| run(self))
    }
}
pub fn wait_for_mcp_servers(
    mut stopped: impl FnMut() -> bool,
    wait: impl FnOnce(&mut dyn FnMut(&str), &mut dyn FnMut() -> bool) -> bool,
    mut status: impl FnMut(&str, &str),
) -> bool {
    if stopped() {
        return false;
    }
    wait(&mut |message| status("lifecycle", message), &mut stopped) && !stopped()
}
pub fn skip_context_files(policy: Option<&Value>, config: &Value, platform: &str) -> bool {
    policy.map_or_else(
        || config["gateway"]["platforms"][platform]["skip_context_files"] == true,
        |p| p["ignore_rules"] == true,
    )
}
pub fn refresh_local_compaction(
    policy: &Value,
    api_mode: &str,
    fallback: bool,
    config: &Value,
    apply: impl FnOnce(&Value),
) -> bool {
    if policy["ignore_user_config"] == true
        || !matches!(policy["source"].as_str(), Some("cli" | "tui" | "gui"))
        || (api_mode != "codex_responses" && !fallback)
        || !config["compression"].is_object()
    {
        return false;
    }
    apply(&config["compression"]);
    true
}
#[derive(Clone, PartialEq, Eq)]
pub struct AgentKey {
    pub profile: String,
    pub route: String,
    pub session_id: String,
    /// Host-calculated fingerprint of effective model, toolsets, device and context policy.
    pub signature: String,
}
pub struct AgentSlot<A> {
    pub key: AgentKey,
    pub agent: A,
    pub message_count: Option<i64>,
    pub fallback_active: bool,
}
pub struct AgentCache<A> {
    slots: VecDeque<AgentSlot<A>>,
    capacity: usize,
}
impl<A> AgentCache<A> {
    pub fn new(capacity: usize) -> Self {
        Self {
            slots: VecDeque::new(),
            capacity,
        }
    }
    /// Remove before reuse so that simultaneous turns never share a mutable agent.
    pub fn resolve_turn_agent(
        &mut self,
        key: AgentKey,
        store: &impl SessionRepository,
        runtime_locked: bool,
        current: impl Fn() -> bool,
        build: impl FnOnce() -> SessionResult<A>,
        mut release: impl FnMut(A),
    ) -> SessionResult<(AgentSlot<A>, bool)> {
        let abandoned = || AuthorityRefusal::new("stale_generation");
        if !current() {
            return Err(abandoned());
        }
        if [&key.profile, &key.route, &key.signature, &key.session_id]
            .iter()
            .any(|s| s.is_empty())
        {
            return Err(AuthorityRefusal::new("invalid_params"));
        }
        let state = store
            .get(SessionId(key.session_id.clone()))
            .map_err(|_| AuthorityRefusal::new("storage_unavailable"))?;
        let count = state.as_ref().map(|r| r.message_count);
        let ended = state.as_ref().is_none_or(|r| {
            r.end_reason.is_some() || super::session_lifecycle::is_delegate_child_row(r)
        });
        if let Some(index) = self
            .slots
            .iter()
            .position(|slot| slot.key.profile == key.profile && slot.key.route == key.route)
        {
            if let Some(slot) = self.slots.remove(index) {
                if !ended
                    && slot.key == key
                    && slot.message_count == count
                    && !(runtime_locked && slot.fallback_active)
                    && current()
                {
                    return Ok((slot, true));
                }
                release(slot.agent);
            }
        }
        if !current() {
            return Err(abandoned());
        }
        let agent = build()?;
        if !current() {
            release(agent);
            return Err(abandoned());
        }
        Ok((
            AgentSlot {
                key,
                message_count: count,
                agent,
                fallback_active: false,
            },
            false,
        ))
    }
    pub fn release_turn(
        &mut self,
        mut slot: AgentSlot<A>,
        final_count: Option<i64>,
        still_current: bool,
        mut release: impl FnMut(A),
    ) {
        if !still_current || self.capacity == 0 {
            release(slot.agent);
            return;
        }
        if let Some(i) = self
            .slots
            .iter()
            .position(|s| s.key.profile == slot.key.profile && s.key.route == slot.key.route)
        {
            if let Some(previous) = self.slots.remove(i) {
                release(previous.agent)
            }
        }
        slot.message_count = final_count;
        self.slots.push_back(slot);
        while self.slots.len() > self.capacity {
            if let Some(evicted) = self.slots.pop_front() {
                release(evicted.agent)
            }
        }
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    TurnRoute {
        request_overrides,
        service_tier,
    }
}

crate::native::inputs::required! {
    TurnRoute {
        model,
        runtime,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Pr {
        data_collection,
        ignore,
        only,
        order,
        require_parameters => false,
        sort,
    }
}
