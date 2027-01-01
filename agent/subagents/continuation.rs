use super::{
    registry::{Approval, Check, Key, Registry, State},
    sessions::stored_child_session,
};
use serde_json::Value;
pub struct Continuation<'a> {
    pub rows: &'a Value,
    pub candidates: &'a [String],
    pub message: &'a str,
    pub expected_endpoint: &'a str,
    pub resolved_endpoint: &'a str,
    pub effects_reconciled: bool,
    pub worktree_ready: bool,
}
/// An authenticated host provides the transcript snapshot and effect verdict. This
/// claims only a queued successor. The caller must separately authorize its start.
pub fn continue_subagent(
    registry: &mut Registry,
    key: &Key,
    request: &Continuation<'_>,
    gate: &mut impl Approval,
) -> Check<Key> {
    let row = registry.lookup(key)?;
    if row.state != State::Resumable
        || !request.effects_reconciled
        || !request.worktree_ready
        || request.expected_endpoint.is_empty()
        || request.expected_endpoint != request.resolved_endpoint
    {
        return Err("continuation not verified");
    }
    let tip = stored_child_session(
        request.rows,
        request.candidates,
        &key.id,
        &[row.session.as_str()],
    )
    .ok_or("unverified child lineage")?;
    registry.resume(key, tip, request.message, gate)
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        reason,
    }
    Record {
        endpoint,
        goal,
        route_request,
        session_id,
        state,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Spec {
        context,
        endpoint,
        model,
        toolsets || null,
    }
}

crate::native::inputs::required! {
    Owed {
        output_schema,
    }
    Spec {
        goal,
        route,
        session_id,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Owed {
        outcome,
        output_schema,
        resume_mode,
    }
}

crate::native::inputs::edits! {
    Record {
        pop_resume remove ["resume"] => null,
    }
}

crate::native::inputs::checks! {
    Owed {
        outcome_is_completed ["outcome"] eq => "completed",
        resume_mode_is_null ["resume_mode"] eq => null,
    }
    Record {
        state_is_not_resumable ["state"] ne => "resumable",
    }
}
