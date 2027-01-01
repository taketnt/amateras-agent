//! Connection management entry point. Hosted rows are supplied by the host, never fetched here.
use super::{
    mcp::{run_mcp_operation, ConfigHost},
    mcp_ops::build_mcp_status_rows,
    targets::{normalize_targets, parse_status_filter, status_query_matches, validate_action},
    turn::{connection_surface, SIDE},
};
use crate::{
    approval::context::{ApprovalContext, ScopedGate},
    tools::mcp::{manager::MCPManager, transport::TransportHost},
};
use serde_json::{json, Value};
pub fn filter_hosted_rows(
    rows: &[Value],
    state: Option<&str>,
    query: Option<&str>,
    visible: &dyn Fn(&str) -> bool,
) -> Vec<Value> {
    rows.iter()
        .filter_map(|row| {
            let name = row["connector"].as_str().or_else(|| row["name"].as_str())?;
            let connected = row["connected"] == true;
            if !visible(name) || !status_query_matches(query, &[name]) {
                return None;
            }
            match state {
                Some("disabled" | "error") => return None,
                Some("connected") if !connected => return None,
                Some("needs_auth" | "not_connected") if connected => return None,
                _ => {}
            }
            Some(json!({"connector":name,"connected":connected}))
        })
        .collect()
}
pub struct ConnectionView<'a> {
    pub servers: &'a Value,
    pub hosted: &'a [Value],
    pub visible_count: &'a dyn Fn(&str) -> Option<usize>,
}
pub fn manage_connections<H: TransportHost>(
    args: &Value,
    ctx: &ApprovalContext,
    gate: &mut ScopedGate,
    host: &mut impl ConfigHost,
    manager: &MCPManager<H>,
    request: ConnectionView<'_>,
) -> Result<Value, &'static str> {
    let ConnectionView {
        servers,
        hosted,
        visible_count,
    } = request;
    if !args.is_object() || connection_surface() == SIDE {
        return Err("connection management unavailable");
    }
    let action = args["action"]
        .as_str()
        .unwrap_or("status")
        .trim()
        .to_ascii_lowercase();
    let (accounts, targets) = normalize_targets(&args["connectors"])?;
    validate_action(&action, &accounts, &targets)?;
    if action != "status" {
        if !accounts.is_empty() {
            return Err("hosted management unavailable");
        }
        return run_mcp_operation(ctx, gate, host, &action, &targets, servers);
    }
    let filter = parse_status_filter(args)?;
    gate.authorize(
        ctx,
        "manage_connections",
        &json!({"action":"status","kind":filter.kind,"state":filter.state,
        "query":filter.query,"connectors":accounts.iter().map(|t|&t.name).collect::<Vec<_>>(),
        "mcp":targets.iter().map(|t|&t.name).collect::<Vec<_>>() }),
    )?;
    let mut result = json!({});
    if filter.kind != "mcp" {
        result["connectors"] = json!(filter_hosted_rows(
            hosted,
            filter.state.as_deref(),
            filter.query.as_deref(),
            &|name| {
                host.authorized_target(ctx, "status", name)
                    && (accounts.is_empty()
                        || accounts.iter().any(|t| t.name.eq_ignore_ascii_case(name)))
            }
        ));
    }
    if filter.kind != "hosted" || !targets.is_empty() {
        let mut names = targets.iter().map(|t| t.name.clone()).collect::<Vec<_>>();
        if names.is_empty() && filter.kind == "mcp" {
            names.extend(accounts.iter().map(|t| t.name.clone()))
        }
        result["mcp_servers"] = json!(build_mcp_status_rows(
            &manager.status(),
            servers,
            &names,
            &filter,
            &|name| {
                if host.authorized_target(ctx, "status", name) {
                    visible_count(name)
                } else {
                    None
                }
            }
        ));
    }
    Ok(result)
}
#[test]
fn hidden_status() {
    let rows = [
        json!({"connector":"slack","connected":true}),
        json!({"connector":"other","connected":true}),
    ];
    assert_eq!(
        filter_hosted_rows(&rows, Some("connected"), None, &|s| s == "slack").len(),
        1
    );
    assert!(filter_hosted_rows(&rows, Some("error"), None, &|_| true).is_empty());
}

crate::native::inputs::fields! {
    Args {
        action || "status",
        connectors,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        connected,
        connector,
        name || "",
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Parsed {
        connectors || [],
        hint,
        unknown,
    }
}

crate::native::inputs::required! {
    Parsed {
        error,
        hint,
        unknown,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Parsed {
        error ["error"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Row {
        connector_or_name ["connector", "name"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Kw {
        session_id,
        tool_call_id,
    }
}

crate::native::inputs::assign! {
    Payload {
        set_connectors ["connectors"],
        set_hint ["hint"],
        set_hosted_available ["hosted_available"] => false,
        set_hosted_error ["hosted_error"],
        set_mcp_servers ["mcp_servers"],
        set_unknown ["unknown"],
    }
}

crate::native::inputs::checks! {
    Parsed {
        has_hint ["hint"] truthy,
        has_unknown ["unknown"] truthy,
    }
    Row {
        has_connected ["connected"] truthy,
    }
}

crate::native::inputs::normalized! {
    Args {
        action_strip_lower ["action"] trim_lower true true => "status",
    }
}
