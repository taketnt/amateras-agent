//! Dispatch decisions and registered-command plans. This module never runs a shell.
use super::run_inbound_consumer::{ConsumerResult, HookError};
pub use super::session_claim_return::give_back_claim;
use serde_json::{json, Value};
pub const EXEC_QUICK_COMMAND_TIMEOUT: u64 = 30;
#[derive(Debug, PartialEq, Eq)]
pub enum BeforeTurn {
    Continue,
    DetachedHygiene,
    Return(Option<String>),
}
pub fn before_turn(
    internal: bool,
    executing_admission: bool,
    post: impl FnOnce() -> Result<ConsumerResult, HookError>,
    detached_active: bool,
    compression_released: bool,
) -> Result<BeforeTurn, HookError> {
    if !internal && !executing_admission {
        if let ConsumerResult::Handled(reply) = post()? {
            return Ok(BeforeTurn::Return(reply));
        }
    }
    Ok(if detached_active {
        BeforeTurn::DetachedHygiene
    } else if compression_released {
        BeforeTurn::Continue
    } else {
        BeforeTurn::Return(None)
    })
}
pub fn pre_gateway_dispatch_hook(
    event: &mut Value,
    executing_admission: bool,
    results: &[Value],
) -> bool {
    if executing_admission {
        return true;
    }
    for result in results {
        match result["action"].as_str() {
            Some("skip") => return false,
            Some("rewrite") => {
                if let Some(text) = result["text"].as_str() {
                    event["text"] = json!(text)
                }
                break;
            }
            Some("allow") => break,
            _ => {}
        }
    }
    true
}
pub fn quick_command<'a>(config: &'a Value, command: &str) -> Option<(&'a str, &'a Value)> {
    let commands = config["quick_commands"].as_object()?;
    let key = command.trim_start_matches('/');
    if let Some((k, v)) = commands.get_key_value(key) {
        return Some((k, v));
    }
    let mut keys = commands.iter().filter(|(k, _)| k.eq_ignore_ascii_case(key));
    let found = keys.next()?;
    keys.next().is_none().then_some((found.0.as_str(), found.1))
}
pub fn command_args(event: &Value) -> &str {
    event["text"]
        .as_str()
        .unwrap_or("")
        .trim()
        .split_once(char::is_whitespace)
        .map_or("", |(_, a)| a.trim())
}
pub fn expand_alias_quick_command(event: &mut Value, command: &Value) -> Option<String> {
    let target = command["target"].as_str()?.trim().trim_start_matches('/');
    let name = target.split_whitespace().next()?;
    let text = format!("/{target} {}", command_args(event));
    event["text"] = json!(text.trim_end());
    Some(name.into())
}
pub fn command_hook_context(event: &Value, alias: &str, canonical: &str) -> Value {
    let args = command_args(event);
    json!({"platform":event["source"]["platform"],"user_id":event["source"]["user_id"],
        "command":canonical,"raw_command":alias,"args":args,"raw_args":args})
}
#[derive(Debug, PartialEq, Eq)]
pub enum CommandAction {
    Continue(String),
    Handled(Option<String>),
    Denied(String),
    ReturnClaim,
    /// Re-resolve the trusted configuration and require a scoped execution decision at dispatch.
    RequireExecApproval {
        registered_key: String,
        timeout_seconds: u64,
    },
    Plugin {
        registered_key: String,
        arguments: String,
    },
}
pub fn command_hooks(event: &mut Value, canonical: &str, results: &[Value]) -> CommandAction {
    for result in results {
        let message = result["message"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        match result["decision"]
            .as_str()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "deny" => {
                return CommandAction::Denied(
                    message.unwrap_or_else(|| "gateway.hooks.command_blocked".into()),
                )
            }
            "handled" => return CommandAction::Handled(message),
            "rewrite" => {
                let name = result["command_name"]
                    .as_str()
                    .unwrap_or("")
                    .trim()
                    .trim_start_matches('/');
                if !name.is_empty() && !name.contains(char::is_whitespace) {
                    let args = result["raw_args"].as_str().unwrap_or("").trim();
                    event["text"] = json!(format!("/{name} {args}").trim_end());
                    return CommandAction::Continue(name.into());
                }
            }
            _ => {}
        }
    }
    CommandAction::Continue(canonical.into())
}
pub struct Dispatch<'a> {
    pub config: &'a Value,
    pub draining: bool,
    pub admitted_before_drain: bool,
    pub busy: bool,
    pub run_elsewhere: bool,
}
pub fn dispatch_quick_and_plugin_commands(
    event: &mut Value,
    command: &str,
    ctx: &Dispatch<'_>,
    allowed: impl Fn(&str) -> bool,
    registered: impl Fn(&str) -> Option<(String, bool)>,
) -> CommandAction {
    if ctx.draining && !ctx.admitted_before_drain {
        return CommandAction::ReturnClaim;
    }
    let mut name = command.trim_start_matches('/').to_owned();
    let deny = || CommandAction::Denied("gateway.hooks.command_blocked".into());
    if let Some((key, cfg)) = quick_command(ctx.config, &name) {
        if ctx.busy {
            return CommandAction::Continue(name);
        }
        if !allowed(&key.to_ascii_lowercase()) {
            return deny();
        }
        match cfg["type"].as_str() {
            Some("exec") => {
                if ctx.run_elsewhere {
                    return deny();
                }
                if cfg["command"].as_str().is_none_or(|s| s.trim().is_empty()) {
                    return CommandAction::Denied("gateway.quick_command.no_command".into());
                }
                return CommandAction::RequireExecApproval {
                    registered_key: key.into(),
                    timeout_seconds: EXEC_QUICK_COMMAND_TIMEOUT,
                };
            }
            Some("alias") => {
                let Some(target) = expand_alias_quick_command(event, cfg) else {
                    return CommandAction::Denied("gateway.quick_command.no_target".into());
                };
                name = target;
                if !allowed(&name.to_ascii_lowercase()) {
                    return deny();
                }
            }
            _ => return CommandAction::Denied("gateway.quick_command.unsupported_type".into()),
        }
    }
    if let Some((key, mid_turn)) = registered(&name) {
        if ctx.busy && !mid_turn {
            return CommandAction::Continue(name);
        }
        if !allowed(&key) {
            return deny();
        }
        return CommandAction::Plugin {
            registered_key: key,
            arguments: command_args(event).into(),
        };
    }
    CommandAction::Continue(name)
}
pub fn quick_command_reply(
    stdout: &str,
    stderr: &str,
    timed_out: bool,
    redact: impl FnOnce(&str) -> Option<String>,
) -> String {
    if timed_out {
        return "gateway.quick_command.timed_out".into();
    }
    let text = if stdout.is_empty() { stderr } else { stdout }.trim();
    if text.is_empty() {
        return "gateway.quick_command.no_output".into();
    }
    redact(text).unwrap_or_else(|| "[REDACTED]".into())
}

crate::hermes_cli::config::readers! {
    Cfg {
        quick_commands,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    HookResult {
        command_name => "",
        decision => "",
        message,
        raw_args => "",
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        quick_commands,
    }
    Qcmd {
        command => "",
        target || "",
        type_field ["type"],
    }
}

crate::native::inputs::normalized! {
    HookResult {
        command_name_strip ["command_name"] trim true false => "",
        decision_strip_lower ["decision"] trim_lower true false => "",
        raw_args_strip ["raw_args"] trim true false => "",
    }
    Qcmd {
        target_strip ["target"] trim false true => "",
    }
}
