//! Goal and loop command adapters. Follow-up turns remain requests until host admission.
use super::{
    run_busy::{BusyQueue, Enqueued},
    run_goals::{synthetic_prompt_event, HeartbeatWatches},
    session_command_sink::CommandSink,
    slash_access::SlashAccessPolicy,
};
use serde_json::{json, Value};

pub fn authorize_goal(
    policy: &SlashAccessPolicy,
    user: &str,
    args: &str,
    admin: bool,
) -> Result<(), &'static str> {
    let mut words = args.split_whitespace();
    let verb = words.next().unwrap_or("").to_ascii_lowercase();
    if !policy.can_run_form(user, "goal", args) {
        return Err(if crate::hermes_cli::goal_command::is_subgoal_form(args) {
            "goal_add_denied"
        } else {
            "permission_denied"
        });
    }
    if verb == "gate" && words.next().is_some_and(|s| s.eq_ignore_ascii_case("add")) && !admin {
        return Err("gateway.goal.gate_add_admin_only");
    }
    Ok(())
}
pub fn goal_turn(event: &Value, prompt: &str, kickoff: bool) -> Value {
    let mut turn = synthetic_prompt_event(&event["source"], prompt, false);
    turn["inherit_channel_pin"] = json!(!kickoff);
    let media = kickoff
        && event["media_urls"]
            .as_array()
            .is_some_and(|v| !v.is_empty());
    for k in [
        "message_id",
        "edit_revision",
        "channel_prompt",
        "auto_skill",
    ] {
        turn[k] = if kickoff {
            event[k].clone()
        } else {
            Value::Null
        };
    }
    if media {
        turn["message_type"] = event["message_type"].clone();
    }
    for k in [
        "media_urls",
        "media_types",
        "media_text_inlined",
        "media_filenames",
    ] {
        turn[k] = if media && event[k].is_array() {
            event[k].clone()
        } else {
            json!([])
        };
    }
    turn
}
pub fn apply_goal_result(
    event: &Value,
    args: &str,
    result: &Value,
    queue: &mut BusyQueue<'_>,
    sink: Option<&mut CommandSink>,
) -> Result<String, &'static str> {
    if result["clear_pending"] == true
        || result["clear_pending"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
    {
        queue.clear_goal_continuations();
    }
    if let Some(prompt) = result["prompt"].as_str().filter(|s| !s.is_empty()) {
        let kickoff = result["kickoff"] == true;
        if let Some(sink) = sink {
            sink.prompt = Some(prompt.to_owned());
            if !kickoff {
                sink.goal_resume = result["resume_token"].as_str().map(str::to_owned);
                sink.display = Some(format!(
                    "/goal {}",
                    if args.trim().is_empty() {
                        "resume"
                    } else {
                        args.trim()
                    }
                ));
            }
        } else if queue.enqueue(goal_turn(event, prompt, kickoff), false) != Enqueued::Queued {
            return Err("queue_full");
        }
    }
    Ok(result["output"].as_str().unwrap_or("").to_owned())
}
pub fn loop_route(source: &Value) -> Value {
    let mut route = json!({});
    for k in [
        "platform",
        "chat_id",
        "chat_type",
        "thread_id",
        "user_id",
        "user_name",
        "profile",
    ] {
        if let Some(s) = source[k].as_str().filter(|s| !s.is_empty()) {
            route[k] = json!(s);
        }
    }
    route
}
pub fn apply_loop_result(
    watches: &mut HeartbeatWatches,
    key: &str,
    sid: &str,
    source: &Value,
    result: &Value,
    goal_blocks: bool,
) -> Result<Value, &'static str> {
    if sid.is_empty() {
        return Err("gateway.loop.no_session");
    }
    match result["heartbeat"].as_str() {
        Some("resume") => watches.register(key, source, sid),
        Some("stop" | "clear" | "cancel" | "off") => watches.unregister(key),
        _ => {}
    }
    Ok(json!({"output":result["output"],"deferred_by_goal":result["created"]==true && goal_blocks}))
}
pub fn review_request(
    kind: &str,
    sid: &str,
    history: &[Value],
    focus: &str,
    attachments: &[Value],
    running: bool,
) -> Result<Value, &'static str> {
    if !matches!(kind, "review" | "refine") || sid.is_empty() || history.is_empty() {
        return Err("missing_session");
    }
    if running {
        return Err("session_busy");
    }
    Ok(
        json!({"command":kind,"session_id":sid,"snapshot":history,"instructions":focus.trim(),"attachments":attachments}),
    )
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        created,
        heartbeat,
        output || "",
    }
}

crate::native::inputs::checks! {
    Result {
        has_created ["created"] truthy,
        heartbeat_is_resume ["heartbeat"] eq => "resume",
    }
}
