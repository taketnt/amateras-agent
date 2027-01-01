use super::{
    registry::{Action, Approval, Check, Key, Registry, State},
    routes::TaskRoute,
};
use serde_json::Value;

pub fn normalize_role(role: &str) -> &'static str {
    if role.trim().eq_ignore_ascii_case("orchestrator") {
        "orchestrator"
    } else {
        "leaf"
    }
}
pub fn child_compression_cap_tokens(raw: &Value) -> Option<u64> {
    raw.as_f64()
        .filter(|n| *n >= 16000.0 && *n < u64::MAX as f64)
        .map(|n| n as u64)
}
pub fn oneshot_spawn_budget(cap: usize, spent: usize, requested: usize) -> Check<()> {
    if cap > 0 && requested > cap.saturating_sub(spent) {
        Err("oneshot budget exhausted")
    } else {
        Ok(())
    }
}
#[derive(Clone, Debug)]
pub struct SpawnPlan {
    pub key: Key,
    pub session: String,
    pub task_index: usize,
    pub goal: String,
    pub role: String,
    pub route: TaskRoute,
    pub depth: usize,
    pub context: Option<String>,
}
pub struct Limits {
    pub max_depth: usize,
    pub concurrent: usize,
    pub oneshot_cap: usize,
    pub spent: usize,
}
impl Limits {
    pub fn validate_batch(&self, plans: &[SpawnPlan], registry: &Registry) -> Check<()> {
        let first = plans.first().ok_or("empty delegation")?;
        let mut keys = std::collections::BTreeSet::new();
        let mut tasks = std::collections::BTreeSet::new();
        for p in plans {
            if !p.key.valid()
                || p.key.owner != first.key.owner
                || p.key.generation != first.key.generation
                || p.goal.trim().is_empty()
                || p.session.trim().is_empty()
                || p.depth == 0
                || p.depth > self.max_depth
                || !keys.insert(&p.key.id)
                || !tasks.insert(p.task_index)
            {
                return Err("invalid delegation batch");
            }
        }
        oneshot_spawn_budget(self.oneshot_cap, self.spent, plans.len())?;
        if registry.is_spawn_paused()
            || registry
                .active(&first.key.owner)
                .count()
                .saturating_add(plans.len())
                > self.concurrent
        {
            return Err("delegation capacity");
        }
        Ok(())
    }
    /// Consume one launch permit without starting a harness or model.
    pub fn claim(
        &mut self,
        plan: &SpawnPlan,
        now: u64,
        registry: &mut Registry,
        gate: &mut impl Approval,
    ) -> Check<()> {
        let r = registry.lookup(&plan.key)?;
        if registry.is_spawn_paused()
            || r.state != State::Queued
            || r.session != plan.session
            || r.task_index != plan.task_index
            || plan.goal.trim().is_empty()
            || plan.depth == 0
            || plan.depth > self.max_depth
            || registry
                .active(&plan.key.owner)
                .filter(|r| r.started_at.is_some())
                .count()
                >= self.concurrent
        {
            return Err("start refused");
        }
        oneshot_spawn_budget(self.oneshot_cap, self.spent, 1)?;
        let spent = self.spent.checked_add(1).ok_or("budget overflow")?;
        gate.approve(&plan.key, Action::Start(plan))?;
        registry.claim_start(&plan.key, now)?;
        self.spent = spent;
        Ok(())
    }
}

pub struct Dispatch<'a> {
    pub db: &'a mut rusqlite::Connection,
    pub owner: &'a super::owner_identity::ExecutionOwner,
    pub registry: &'a mut Registry,
    pub limits: &'a mut Limits,
}
impl Dispatch<'_> {
    /// The callback consumes the permit once. An ambiguous response leaves the
    /// receipt reserved for reconciliation, even across process restarts.
    pub fn submit(
        &mut self,
        request: &str,
        plan: &SpawnPlan,
        now: u64,
        gate: &mut impl Approval,
        send: impl FnOnce(&SpawnPlan) -> Result<(), String>,
    ) -> Result<Value, String> {
        if plan.key.owner != self.owner.parent
            || i64::try_from(plan.key.generation) != Ok(self.owner.generation)
        {
            return Err("stale delegation owner".into());
        }
        let route = &plan.route;
        let payload = serde_json::json!({"id":plan.key.id,"session":plan.session,"index":plan.task_index,
        "goal":plan.goal,"context":plan.context,"role":plan.role,"depth":plan.depth,
        "backend":route.backend,"label":route.label,"model":route.model,"reasoning":route.reasoning_effort,
        "instructions":route.instructions,"toolsets":route.toolsets});
        super::dispatch_receipts::admit(self.db, self.owner, request, &payload, |admission| {
            self.limits.claim(plan, now, self.registry, gate)?;
            admission.note_delegation(&plan.key.id)?;
            send(plan)?;
            admission.note_submitted(false)?;
            Ok(serde_json::json!({"status":"dispatched","delegation_id":plan.key.id}))
        })
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        turn_exit_reason,
    }
}

pub const CHILD_CAP_MIN: usize = 16_000;

crate::native::inputs::required! {
    Rt {
        base_url,
        provider,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Creds {
        model,
        provider,
    }
    Rt {
        requested_provider,
    }
}

crate::native::inputs::edits! {
    Entry {
        pop_child_role remove ["_child_role"] => null,
    }
}

crate::native::inputs::assign! {
    ChildSessionRef {
        set_session_id ["session_id"],
    }
    Entry {
        set_unstarted_auto ["unstarted_auto"] => true,
    }
    Rt {
        set_service_tier ["service_tier"],
    }
}
