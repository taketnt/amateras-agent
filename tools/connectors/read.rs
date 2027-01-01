//! Read-only access to an already connected MCP session. The transport owns its RPC timeout.
use super::gateway::names::vendor_slug_candidates;
use crate::{
    approval::context::ApprovalContext,
    tools::mcp::{
        manager::MCPManager,
        policy::{McpPolicy, Trust},
        schema::mcp_prefixed_tool_name,
        transport::{sensitive_arguments, TransportHost},
    },
};
use serde_json::{json, Value};
use std::time::Instant;

pub const READ_TIMEOUT_SECONDS: u64 = 90;
pub const MCP_PREFIX: &str = "mcp:";
pub fn read_tool_slug(rows: &[Value], connector: &str, tool: &str) -> Result<String, &'static str> {
    for slug in vendor_slug_candidates(connector, tool) {
        let mut found = false;
        for row in rows.iter().filter(|r| r["slug"] == slug) {
            if row["facet"] != "read" {
                return Err("NOT_READ_ONLY");
            }
            found = true;
        }
        if found {
            return Ok(slug);
        }
    }
    Err("TOOL_NOT_FOUND")
}
pub struct ReadRequest<'a> {
    pub connector: &'a str,
    pub tool: &'a str,
    pub args: &'a Value,
    pub deadline: Instant,
}
pub fn read_connector<H: TransportHost>(
    manager: &mut MCPManager<H>,
    policy: &mut McpPolicy,
    ctx: &ApprovalContext,
    request: ReadRequest<'_>,
    authorized_read: impl FnOnce(&str, &str, &Value) -> bool,
) -> Result<Value, &'static str> {
    let ReadRequest {
        connector,
        tool,
        args,
        deadline,
    } = request;
    if Instant::now() >= deadline {
        return Err("TIMEOUT");
    }
    let server = connector
        .strip_prefix(MCP_PREFIX)
        .ok_or("SERVER_NOT_FOUND")?;
    if policy.server() != server
        || !policy.allows(tool)
        || !manager.connected_names().contains(server)
    {
        return Err("SERVER_NOT_FOUND");
    }
    if policy.trust() != Trust::Full || !args.is_object() || sensitive_arguments(args) {
        return Err("NOT_READ_ONLY");
    }
    let name = mcp_prefixed_tool_name(server, tool);
    let mut matches = manager
        .registered_tools()
        .into_iter()
        .filter(|(n, _)| n == &name);
    let (_, schema) = matches.next().ok_or("TOOL_NOT_FOUND")?;
    if matches.next().is_some()
        || schema["name"] != tool
        || schema["annotations"]["readOnlyHint"] != true
        || schema["annotations"]["destructiveHint"] == true
        || !authorized_read(server, tool, args)
    {
        return Err("NOT_READ_ONLY");
    }
    if Instant::now() >= deadline {
        return Err("TIMEOUT");
    }
    let value = manager
        .call_tool_until(policy, ctx, &name, args, Some(deadline))
        .map_err(|_| "MCP_ERROR")?;
    if Instant::now() >= deadline {
        return Err("TIMEOUT");
    }
    if value["isError"] == true {
        return Err("TOOL_ERROR");
    }
    Ok(json!({"connector":connector,"tool":tool,"data":value}))
}
#[test]
fn conflicting_facets() {
    let slug = vendor_slug_candidates("slack", "READ")[0].clone();
    assert_eq!(
        read_tool_slug(
            &[
                json!({"slug":slug,"facet":"read"}),
                json!({"slug":slug,"facet":"write"})
            ],
            "slack",
            "READ"
        ),
        Err("NOT_READ_ONLY")
    );
}

crate::hermes_cli::config::readers! {
    Config {
        trust,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Block {
        text,
    }
    Data {
        content => [],
        is_error ["isError"],
    }
    Error {
        details,
    }
    Result {
        data,
        error,
        files,
        notice,
    }
}

pub const MCP_TIMEOUT_SECONDS: f64 = 60.0;

crate::native::inputs::required! {
    Block {
        text,
    }
    Error {
        code,
        message,
    }
    Facts {
        files,
    }
    Outcome {
        error,
        result,
    }
    Result {
        files,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Outcome {
        error ["error"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Result {
        error_or_notice ["error", "notice"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        trust,
    }
}

crate::native::inputs::assign! {
    Facts {
        set_files ["files"],
    }
    Outcome {
        set_error ["error"],
        set_result ["result"],
    }
}

crate::native::inputs::checks! {
    Data {
        has_is_error ["isError"] truthy,
    }
    Result {
        has_files ["files"] truthy,
    }
}
