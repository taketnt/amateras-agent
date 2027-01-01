//! Authenticated session commands. Command parsing never invokes a shell.
use super::{
    session_command_sink::{capture, CommandSink},
    session_controls::{invalid, AuthorityConnection, ControlResult},
    session_cron_commands::cron_read,
};
use crate::{hermes_cli::commands::COMMAND_REGISTRY, persistence::core::errors::AuthorityRefusal};
use serde_json::{json, Value};
use std::collections::HashSet;

pub(super) fn split(arg: &str) -> ControlResult<Vec<String>> {
    let mut tokens = vec![];
    let mut word = String::new();
    let mut quote = None;
    let mut started = false;
    let mut iter = arg.chars();
    while let Some(ch) = iter.next() {
        match ch {
            '\\' if quote != Some('\'') => {
                let escaped = iter.next().ok_or_else(invalid)?;
                if quote == Some('"') && !matches!(escaped, '"' | '\\') {
                    word.push('\\');
                }
                started = true;
                word.push(escaped);
            }
            '\'' | '"' if quote.is_none() => {
                quote = Some(ch);
                started = true;
            }
            _ if quote == Some(ch) => quote = None,
            ' ' | '\t' | '\r' | '\n' if quote.is_none() => {
                if started {
                    tokens.push(std::mem::take(&mut word));
                    started = false;
                }
            }
            _ => {
                word.push(ch);
                started = true;
            }
        }
    }
    if quote.is_some() {
        return Err(invalid());
    }
    if started {
        tokens.push(word);
    }
    Ok(tokens)
}
fn first_token(arg: &str) -> ControlResult<String> {
    let mut iter = split(arg)?.into_iter();
    while let Some(token) = iter.next() {
        if token == "--board" {
            iter.next();
        } else if !token.starts_with("--board=") {
            return Ok(token.to_lowercase());
        }
    }
    Ok(String::new())
}

pub fn command_verdict(name: &str, arg: &str) -> ControlResult<&'static str> {
    let verb = arg.split_whitespace().next().unwrap_or("").to_lowercase();
    let verb = verb.as_str();
    Ok(match name {
        "voice" if arg.trim().eq_ignore_ascii_case("tts") => "refused",
        "platforms" if matches!(verb, "pause" | "resume") => "refused",
        "cron" => {
            if cron_read(&split(arg)?.iter().map(String::as_str).collect::<Vec<_>>()).is_some() {
                "read"
            } else {
                "control"
            }
        }
        "title" | "goal" | "loop" | "review" | "refine" | "debug" | "curator" | "autoprune"
        | "pause" | "plan" | "learn" | "init" | "moa" | "blueprint" | "reasoning" | "voice"
        | "approvals" | "footer" | "busy" | "verbose" | "fast" | "personality" | "approve"
        | "deny" => "control",
        "model" if verb == "--runtime" => "control",
        "skills" | "memory"
            if matches!(
                verb,
                "approve" | "apply" | "reject" | "deny" | "drop" | "approval" | "mode"
            ) =>
        {
            "control"
        }
        "skills" if matches!(verb, "" | "pending" | "diff") => "read",
        "memory" if matches!(verb, "" | "pending") => "read",
        "usage" | "suggestions" if arg.trim().is_empty() => "read",
        "kanban"
            if matches!(
                first_token(arg)?.as_str(),
                "" | "help"
                    | "--help"
                    | "-h"
                    | "?"
                    | "list"
                    | "ls"
                    | "show"
                    | "stats"
                    | "assignees"
                    | "context"
                    | "runs"
                    | "log"
                    | "diagnostics"
                    | "diag"
            ) =>
        {
            "read"
        }
        "toolsets" | "platforms" | "help" | "status" | "context" | "version" | "whoami"
        | "insights" | "profile" | "diff" | "bundles" => "read",
        _ => "refused",
    })
}
fn parse_line(text: &str) -> ControlResult<(String, String)> {
    let text = text.trim().trim_start_matches('/').trim_start();
    let (name, arg) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
    if name.is_empty() {
        return Err(invalid());
    }
    Ok((name.to_ascii_lowercase(), arg.trim_start().to_owned()))
}
pub fn parse(params: &Value, dispatch: bool) -> ControlResult<(String, String)> {
    let allowed: &[&str] = if dispatch {
        &["session_id", "profile", "name", "arg"]
    } else {
        &[
            "session_id",
            "profile",
            "command",
            "ask_owner",
            "attachments",
        ]
    };
    super::session_controls::fields(params, allowed)?;
    if params
        .as_object()
        .unwrap()
        .iter()
        .any(|(k, v)| k != "attachments" && !v.is_string())
    {
        return Err(invalid());
    }
    let (name, arg) = parse_line(
        params[if dispatch { "name" } else { "command" }]
            .as_str()
            .ok_or_else(invalid)?,
    )?;
    if dispatch && !arg.is_empty() {
        return Err(invalid());
    }
    Ok((
        name,
        if dispatch {
            params["arg"].as_str().unwrap_or("").into()
        } else {
            arg
        },
    ))
}
pub fn resolve_alias(
    mut name: String,
    mut arg: String,
    quick: &Value,
) -> ControlResult<(String, String)> {
    let mut seen = HashSet::new();
    loop {
        if let Some(cmd) = COMMAND_REGISTRY
            .iter()
            .find(|c| c.name == name || c.aliases.contains(&name.as_str()))
        {
            return Ok((cmd.name.into(), arg));
        }
        if matches!(
            name.as_str(),
            "cron" | "toolsets" | "debug" | "login" | "billing"
        ) {
            return Ok((name, arg));
        }
        let Some(item) = quick.get(name.as_str()) else {
            return Ok((name, arg));
        };
        if !seen.insert(name) {
            return Err(invalid());
        }
        if item["type"] != "alias" {
            return Err(AuthorityRefusal::new("unsupported_command"));
        }
        let (next, prefix) = parse_line(item["target"].as_str().ok_or_else(invalid)?)?;
        name = next;
        arg = match (prefix.is_empty(), arg.is_empty()) {
            (true, _) => arg,
            (_, true) => prefix,
            _ => format!("{prefix} {arg}"),
        };
    }
}
pub struct Command<'a> {
    pub session: &'a str,
    pub name: &'a str,
    pub arg: &'a str,
    pub attachments: &'a [Value],
    pub ask_owner: Option<&'a str>,
}
/// The host checks live source identity and the attachment handles before dispatch.
pub fn execute_command(
    connection: &AuthorityConnection,
    params: &Value,
    dispatch: bool,
    quick: &Value,
    check_live: impl FnOnce(&Command<'_>) -> ControlResult<()>,
    handler: impl FnOnce(&Command<'_>, &mut CommandSink) -> ControlResult<String>,
) -> ControlResult {
    let sid = connection.session(params, "session:read")?;
    let (name, arg) = parse(params, dispatch)?;
    let (name, arg) = resolve_alias(name, arg, quick)?;
    let capability = match command_verdict(&name, &arg)? {
        "read" => "session:read",
        "control" if matches!(name.as_str(), "approve" | "deny") => "session:approve",
        "control" => "session:control",
        _ => return Err(AuthorityRefusal::new("unsupported_command")),
    };
    connection.session(params, capability)?;
    let attach = matches!(name.as_str(), "review" | "refine");
    let attachments = match params.get("attachments") {
        None | Some(Value::Null) => &[][..],
        Some(Value::Array(a)) if attach => a.as_slice(),
        _ => return Err(invalid()),
    };
    let command = Command {
        session: sid,
        name: &name,
        arg: &arg,
        attachments,
        ask_owner: params["ask_owner"].as_str().filter(|s| !s.is_empty()),
    };
    check_live(&command)?;
    let (output, mut sink) = capture(|sink| handler(&command, sink));
    let output = output?;
    if !output.is_empty() {
        sink.notices.push(output);
    }
    let text = sink
        .notices
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    if let Some(prompt) = sink.prompt.filter(|p| !p.is_empty()) {
        connection.session(params, "session:submit")?;
        let typed = params["command"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| format!("/{name} {arg}").trim_end().into());
        let mut result =
            json!({"type":"send","message":prompt,"display":sink.display.unwrap_or(typed)});
        if let Some(goal) = sink.goal_resume {
            result["goal_resume"] = json!(goal);
        }
        if !text.is_empty() {
            result["notice"] = json!(text);
        }
        return Ok(result);
    }
    let mut result = json!({"type":"exec","output":text});
    if attach {
        result["attachments_used"] = json!(sink.attachments_used);
    }
    Ok(result)
}

pub fn matches_setting_commands(value: &str) -> bool {
    matches!(
        value,
        "reasoning"
            | "voice"
            | "approvals"
            | "footer"
            | "busy"
            | "verbose"
            | "yolo"
            | "fast"
            | "personality"
    )
}

crate::native::inputs::fields! {
    Params {
        arg => "",
        ask_owner,
        attachments,
        command => "",
        name => "",
        profile,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        command || "",
        target,
        type_field ["type"],
    }
}

crate::native::inputs::required! {
    Entry {
        type_field ["type"],
    }
    Params {
        attachments,
        profile,
    }
}

crate::native::inputs::checks! {
    Entry {
        type_is_exec ["type"] eq => "exec",
    }
    Params {
        attachments_is_null ["attachments"] eq => null,
        has_profile ["profile"] truthy,
    }
}
