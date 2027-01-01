//! Session-bound control of background commands started by the terminal tool.
use super::{
    registry::{Owner, ToolEntry, ToolRegistry},
    terminal_tool::TerminalTool,
    terminal_tool_result::failure,
};
use crate::{
    approval::context::ApprovalContext,
    terminal_backends::{remote_common::valid_id, streams::TerminalResult},
};
use serde_json::{json, Value};
use std::time::Duration;
pub fn process_schema() -> Value {
    json!({"description":"Poll, briefly wait for or stop a background terminal command in this session.",
        "parameters":{"type":"object","required":["action","process_id"],"additionalProperties":false,
        "properties":{"action":{"type":"string","enum":["poll","wait","kill"]},"process_id":{"type":"string"},
        "timeout":{"type":"integer","minimum":1,"maximum":10,"description":"Maximum seconds for wait only"}}}})
}
pub fn control(tool: &TerminalTool, ctx: &ApprovalContext, args: &Value) -> TerminalResult<Value> {
    let map = args.as_object().ok_or("expected process arguments")?;
    if map
        .keys()
        .any(|key| !matches!(key.as_str(), "action" | "process_id" | "timeout"))
    {
        return Err("unsupported process argument");
    }
    let id = args["process_id"]
        .as_str()
        .filter(|s| valid_id(s))
        .ok_or("invalid process id")?;
    let action = args["action"].as_str().ok_or("missing process action")?;
    if action != "wait" && map.contains_key("timeout") {
        return Err("timeout only supported for wait");
    }
    let wait = match action {
        "kill" => {
            if !tool.stop(ctx, id, true)? {
                return Err("unknown terminal process");
            }
            return Ok(json!({"process_id":id,"status":"termination_requested"}));
        }
        "poll" => Duration::ZERO,
        "wait" => Duration::from_secs(match map.get("timeout") {
            None => 1,
            Some(n) => n
                .as_u64()
                .filter(|n| (1..=10).contains(n))
                .ok_or("invalid wait duration")?,
        }),
        _ => return Err("unsupported process action"),
    };
    let snapshot = tool.poll(ctx, id, wait)?;
    let status = if snapshot.running {
        "running"
    } else if snapshot.timed_out {
        "timed_out"
    } else {
        "exited"
    };
    let mut out = json!({"status":status,"process_id":id,"exit_code":snapshot.returncode,"output":snapshot.output,"total_chars":snapshot.total_chars});
    if let Some(cut) = snapshot.cut {
        out["omitted_chars"] = json!(cut.omitted)
    }
    Ok(out)
}
/// Register separately so hosts can keep their existing process manager.
pub fn register_process_tool(
    tool: &TerminalTool,
    registry: &mut ToolRegistry,
) -> TerminalResult<()> {
    if !tool.supports_background() {
        return Err("background execution unavailable");
    }
    let handle = tool.clone();
    let entry = ToolEntry::new(
        "process_manage",
        "terminal",
        process_schema(),
        Owner::Builtin,
        |_| failure("missing process context").to_string(),
    )
    .with_context_handler(move |ctx, args| {
        control(&handle, ctx, args)
            .unwrap_or_else(failure)
            .to_string()
    });
    registry.register(Some(tool.session_key()), entry, false)
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    ResultData {
        hint => "",
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Command {
        status_check_rollup ["statusCheckRollup"],
    }
    ResultData {
        completion_delivery ["completion_delivery"],
    }
}

crate::native::inputs::assign! {
    ResultData {
        set_approval ["approval"],
        set_auto_backgrounded ["auto_backgrounded"],
        set_completion_delivery ["completion_delivery"],
        set_cwd_fallback ["cwd_fallback"],
        set_heartbeat_ignored ["heartbeat_ignored"],
        set_heartbeat_seconds ["heartbeat_seconds"],
        set_hint ["hint"],
        set_notify_on_complete ["notify_on_complete"],
        set_notify_unsupported ["notify_unsupported"],
        set_persist_on_release ["persist_on_release"] => true,
        set_pty_note ["pty_note"],
        set_subagent_note ["subagent_note"],
        set_watch_patterns ["watch_patterns"],
        set_watch_patterns_ignored ["watch_patterns_ignored"],
    }
}
