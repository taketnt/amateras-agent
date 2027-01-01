//! User-authorized server configuration mutations. No subprocess or network activation.
use super::{
    contract::{Actor, TargetState},
    mcp_launch::launch_target,
    mcp_ops::build_install_plan,
    operation::ConnectionOperation,
    targets::{valid_mcp_name, validate_action, McpTarget},
};
use crate::{
    approval::context::{ApprovalContext, ScopedGate},
    tools::mcp::{
        manager::MCPManager,
        policy::McpPolicy,
        transport::{Endpoint, TransportHost},
    },
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

/// The host commits one compare-and-swap for the whole approved batch.
pub trait ConfigHost {
    fn plugin_owned(&self, name: &str) -> bool;
    fn authorized_target(&self, ctx: &ApprovalContext, action: &str, name: &str) -> bool;
    fn safe_to_display(&self, name: &str, config: &Value) -> bool;
    /// Recheck target permissions atomically with persistence.
    fn compare_and_swap(
        &mut self,
        ctx: &ApprovalContext,
        old: &Value,
        next: &Value,
    ) -> Result<(), &'static str>;
}
pub fn validate_mcp_names(
    action: &str,
    targets: &[McpTarget],
    servers: &Value,
    host: &impl ConfigHost,
) -> Result<(), &'static str> {
    if !servers.is_object() {
        return Err("invalid server map");
    }
    let mut seen = BTreeSet::new();
    for target in targets {
        let name = &target.name;
        if !valid_mcp_name(name)
            || !seen.insert(name.to_ascii_lowercase())
            || host.plugin_owned(name)
        {
            return Err("server unavailable");
        }
        if action != "install" && !servers[name.as_str()].is_object() {
            return Err("server unavailable");
        }
    }
    Ok(())
}
pub fn run_mcp_operation(
    ctx: &ApprovalContext,
    gate: &mut ScopedGate,
    host: &mut impl ConfigHost,
    action: &str,
    targets: &[McpTarget],
    servers: &Value,
) -> Result<Value, &'static str> {
    if !ctx.interactive
        || !ctx.approver_present
        || ctx.cron
        || ctx.single_query
        || ctx.session_key.is_empty()
    {
        return Err("interactive approval required");
    }
    validate_action(action, &[], targets)?;
    if !super::targets::MCP_ACTIONS.contains(&action) {
        return Err("unsupported MCP action");
    }
    if targets
        .iter()
        .any(|t| !host.authorized_target(ctx, action, &t.name))
    {
        return Err("server unavailable");
    }
    validate_mcp_names(action, targets, servers, host)?;
    let mut next = servers.clone();
    let mut prompts = Vec::new();
    for target in targets {
        let name = target.name.as_str();
        let old = servers.get(name);
        if old.is_some_and(|c| !host.safe_to_display(name, c)) {
            return Err("unverified server settings");
        }
        let launch = if action == "install" {
            let plan = build_install_plan(target, old)?;
            if !host.safe_to_display(name, &plan.cfg) {
                return Err("unverified server settings");
            }
            next[name] = plan.cfg;
            Some(plan.launch)
        } else {
            let existing = old.ok_or("server unavailable")?;
            match action {
                "enable" => {
                    Endpoint::parse(name, existing)?;
                    next[name]["enabled"] = json!(true);
                }
                "disable" => next[name]["enabled"] = json!(false),
                "remove" => {
                    next.as_object_mut().ok_or("invalid config")?.remove(name);
                }
                "authorize" => {}
                _ => return Err("unknown action"),
            }
            launch_target(existing)
        };
        let identity = format!(
            "{:x}",
            Sha256::digest(json!([servers[name], next[name]]).to_string().as_bytes())
        );
        prompts.push(json!({"action":action,"server":name,"launch":launch,"identity":identity}));
    }
    for prompt in &prompts {
        gate.authorize(ctx, "manage_connections", prompt)?
    }
    if targets
        .iter()
        .any(|t| !host.authorized_target(ctx, action, &t.name))
    {
        return Err("permission changed");
    }
    if action == "authorize" {
        return Ok(
            json!({"status":"host_authorization_required","servers":targets.iter().map(|t|&t.name).collect::<Vec<_>>() }),
        );
    }
    host.compare_and_swap(ctx, servers, &next)?;
    Ok(json!({"status":"configured","action":action,"changes":targets.len(),"connected":false}))
}
/// Separate explicit connect request. Existing transport verifies server identity and utility policy.
pub fn connect<H: TransportHost>(
    manager: &mut MCPManager<H>,
    policy: &mut McpPolicy,
    ctx: &ApprovalContext,
) -> Result<u64, String> {
    manager.connect(policy, ctx)
}
pub fn apply_answer(
    op: &mut ConnectionOperation,
    name: &str,
    now: f64,
    gate: &mut ScopedGate,
    ctx: &ApprovalContext,
    confirmed: impl FnOnce(&str) -> bool,
    approved_action: impl FnOnce(&str, &str) -> Result<(), &'static str>,
) -> Result<(), &'static str> {
    if op.settled() || !now.is_finite() || op.remaining_seconds(now) <= 0. {
        return Err("operation expired");
    }
    let t = op.target(name).ok_or("unknown_target")?;
    if t.kind != "mcp" {
        return Err("not MCP");
    }
    let action = t.action.clone();
    let actor = match t.state() {
        TargetState::Pending => Actor::BackendWatcher,
        TargetState::Failed => Actor::User,
        _ => return Err("already attempted"),
    };
    gate.authorize(
        ctx,
        "manage_connections",
        &json!({"action":action,"server":name,"call":ctx.tool_call_id}),
    )?;
    op.transition(name, TargetState::Initiated, actor, None)?;
    if approved_action(name, &action).is_err() || !confirmed(name) {
        op.transition(
            name,
            TargetState::Failed,
            Actor::BackendWatcher,
            Some("MCP action refused"),
        )?;
        return Err("MCP action refused");
    }
    op.transition(name, TargetState::Connected, Actor::BackendWatcher, None)?;
    op.settle_if_all_resolved(now);
    Ok(())
}

crate::hermes_cli::config::readers! {
    Config {
        enabled => true,
    }
    Cfg {
        url,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct Work {
        attempt: serde_json::Value => null,
    }
}

pub fn lookup_bare_errors(key: &str) -> Option<&'static str> {
    match key {
        "CancelledError" => {
            Some("tool discovery was interrupted; run the same action again to list the tools")
        }
        "TimeoutError" => Some("the server did not answer in time"),
        _ => None,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        env,
        name || "",
        status || "",
    }
    Snapshot {
        status,
    }
}

pub const PREPARE_WAIT_SECONDS: f64 = 30.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Answer {
        settled_by,
        targets,
    }
}

crate::native::inputs::required! {
    Snapshot {
        status,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Enabled {
        no_mcp ["no_mcp"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        url,
    }
    Config {
        enabled => true,
    }
}

crate::native::inputs::assign! {
    Extra {
        set_discovery_error ["discovery_error"],
    }
    Kwargs {
        set_cfg ["cfg"],
        set_client_redirect_uri ["client_redirect_uri"],
        set_env ["env"],
        set_on_commit ["on_commit"],
    }
    Payload {
        set_note ["note"],
        set_status ["status"],
    }
}

crate::native::inputs::checks! {
    Snapshot {
        status_is_approved ["status"] eq => "approved",
    }
}

crate::native::inputs::normalized! {
    Entry {
        name_strip_lower ["name"] trim_lower true true => "",
        status_lower ["status"] lower true true => "",
    }
}
