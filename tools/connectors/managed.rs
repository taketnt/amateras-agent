//! Fold account state supplied by an authorized host. No portal, guest account, or link creation.
use super::{
    contract::{Actor, TargetState},
    operation::ConnectionOperation,
};
pub fn apply_read(
    operation: &mut ConnectionOperation,
    name: &str,
    alias: Option<&str>,
    repair: Option<&str>,
    attempt: Option<&str>,
    status: &str,
    reason: Option<&str>,
) -> Result<bool, &'static str> {
    if operation.settled() {
        return Ok(false);
    }
    let target = operation.target(name).ok_or("unknown_target")?;
    if target.kind != "connector"
        || target.alias.as_deref() != alias
        || target.repair_id.as_deref() != repair
        || target.attempt.as_deref() != attempt
        || !matches!(
            target.state(),
            TargetState::Pending | TargetState::Initiated
        )
    {
        return Ok(false);
    }
    let (to, actor) = match status {
        "active" => (TargetState::Connected, Actor::BackendWatcher),
        "failed" | "inactive" | "revoked" => (TargetState::Failed, Actor::BackendWatcher),
        "expired" => (TargetState::Expired, Actor::Clock),
        _ => return Ok(false),
    };
    if target.state() == TargetState::Pending && to != TargetState::Failed {
        operation.transition(name, TargetState::Initiated, Actor::BackendWatcher, None)?;
    }
    operation.transition(name, to, actor, reason)?;
    Ok(true)
}

pub fn matches_account_changes(value: &str) -> bool {
    matches!(value, "connect" | "reconnect" | "rename")
}

crate::native::inputs::fields! {
    Args {
        force => false,
    }
    Response {
        results => [],
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        connect_url,
        connection_id,
        connector || "",
        instruction || "",
        status || "",
        status_reason || "",
    }
    Row {
        active,
        alias,
        connection_id ["connectionId"],
        connector => "",
        disabled,
        label,
        status_reason ["statusReason"] || "",
    }
}

pub const WATCH_TICK_SECONDS: f64 = 1.0;
pub const MIN_READ_SECONDS: f64 = 1.0;
pub const MAX_READ_SECONDS: f64 = 10.0;

crate::native::inputs::assign! {
    Body {
        set_turned_off_for_this_agent ["turned_off_for_this_agent"],
    }
    Entry {
        set_retired ["retired"] => true,
    }
    Payload {
        set_note ["note"],
        set_status ["status"],
    }
}

crate::native::inputs::checks! {
    Row {
        has_disabled ["disabled"] truthy,
        status_is_active ["status"] eq => "active",
    }
}

crate::native::inputs::normalized! {
    Entry {
        connector_lower ["connector"] lower true true => "",
    }
    Row {
        connector_lower ["connector"] lower true false => "",
        status_lower ["status"] lower true true => "",
    }
}
