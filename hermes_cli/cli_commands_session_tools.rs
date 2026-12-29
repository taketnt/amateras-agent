//! Local slash-command helpers. Host operations always require explicit approval.
pub use crate::agent::checkpoints::undo_hint::{checkpoint_taken_at, rollback_rewinds_newest_turn};
use crate::agent::interrupt_compat::{request_hard_interrupt, InterruptTarget};
use serde_json::{json, Value};

pub fn command_arg(cmd: &str) -> &str {
    cmd.trim()
        .split_once(char::is_whitespace)
        .map_or("", |(_, s)| s.trim())
}

pub fn shlex_args(cmd: &str) -> Vec<String> {
    let fallback = || cmd.split_whitespace().skip(1).map(str::to_owned).collect();
    let mut words = Vec::new();
    let mut token = String::new();
    let mut started = false;
    let mut quote = None;
    let mut chars = command_arg(cmd).chars();
    while let Some(c) = chars.next() {
        if c.is_whitespace() && quote.is_none() {
            if started {
                words.push(std::mem::take(&mut token));
            }
            started = false;
            continue;
        }
        started = true;
        if quote == Some(c) {
            quote = None;
        } else if matches!(c, '\'' | '"') && quote.is_none() {
            quote = Some(c);
        } else if c == '\\' && quote != Some('\'') {
            let Some(next) = chars.next() else {
                return fallback();
            };
            if quote == Some('"') && !matches!(next, '\\' | '"') {
                token.push('\\');
            }
            token.push(next);
        } else {
            token.push(c);
        }
    }
    if quote.is_some() {
        return fallback();
    }
    if started {
        words.push(token);
    }
    words
}

pub fn rollback_chat_turn(
    history: &[Value],
    user_indices: &[usize],
    taken: Option<(f64, bool)>,
    approved: bool,
    undo: impl FnOnce(bool) -> bool,
) -> bool {
    approved
        && !history.is_empty()
        && rollback_rewinds_newest_turn(history, user_indices, taken)
        && undo(false)
}

pub fn handle_stop_command(
    approved: bool,
    active: Option<&dyn InterruptTarget>,
    stop_background: impl FnOnce() -> bool,
) -> Result<Value, &'static str> {
    if !approved {
        return Err("stop denied");
    }
    let interrupted = active.is_some_and(|target| request_hard_interrupt(target, None, None));
    Ok(json!({"interrupted":interrupted,"background_stopped":stop_background()}))
}

fn copy_text(value: &Value) -> String {
    if let Some(text) = value.as_str() {
        return text.trim().into();
    }
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|part| {
            let text = match part["type"].as_str() {
                Some("text" | "output_text") => part["text"].as_str()?,
                None => part.as_str()?,
                _ => return None,
            };
            (!text.trim().is_empty()).then_some(text.trim())
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn select_copy(history: &[Value], command: &str) -> Result<(usize, String), &'static str> {
    let arg = command_arg(command);
    let rows: Vec<_> = history
        .iter()
        .filter(|m| m["role"] == "assistant")
        .collect();
    if rows.is_empty() {
        return Err("no assistant responses");
    }
    if arg.is_empty() {
        return rows
            .iter()
            .enumerate()
            .rev()
            .find_map(|(i, row)| {
                let text = copy_text(&row["content"]);
                (!text.is_empty()).then_some((i + 1, text))
            })
            .ok_or("no copyable responses");
    }
    let n = arg
        .parse::<usize>()
        .map_err(|_| "expected response number")?;
    let row = n
        .checked_sub(1)
        .and_then(|i| rows.get(i))
        .ok_or("invalid response number")?;
    let text = copy_text(&row["content"]);
    if text.is_empty() {
        return Err("response contains no text");
    }
    Ok((n, text))
}

pub trait LocalSessionTools {
    fn approve(&self, command: &str, args: &[String]) -> bool;
    fn write_local_clipboard(&mut self, text: &str) -> bool;
    fn configure_tools(
        &mut self,
        action: &str,
        names: &[String],
    ) -> Result<Vec<String>, &'static str>;
    fn reset_session(&mut self, enabled: &[String]) -> Result<(), &'static str>;
    fn local_command(&mut self, command: &str, args: &[String]) -> Result<Value, &'static str>;
}

pub fn handle_command(
    host: &mut impl LocalSessionTools,
    command: &str,
    history: &[Value],
) -> Result<Value, &'static str> {
    let name = command.split_whitespace().next().ok_or("missing command")?;
    if !matches!(
        name,
        "/tools"
            | "/copy"
            | "/agents"
            | "/journey"
            | "/image"
            | "/paste"
            | "/pause"
            | "/autoprune"
            | "/profile"
    ) {
        return Err("unsupported session command");
    }
    let args = shlex_args(command);
    if !host.approve(name, &args) {
        return Err("operation denied");
    }
    match name {
        "/copy" => {
            let (index, text) = select_copy(history, command)?;
            if !host.write_local_clipboard(&text) {
                return Err("clipboard unavailable");
            }
            Ok(json!({"copied":index}))
        }
        "/tools" => {
            let action = args.first().map_or("", String::as_str);
            if !matches!(action, "list" | "enable" | "disable") {
                return host.local_command("/tools", &[]);
            }
            let mutate = action != "list";
            let names = if mutate { &args[1..] } else { &[] };
            if mutate && (names.is_empty() || names.iter().any(|s| s.trim().is_empty())) {
                return Err("missing tool names");
            }
            let mut enabled = host.configure_tools(action, names)?;
            enabled.sort();
            if mutate {
                host.reset_session(&enabled)?;
            }
            Ok(json!({"enabled_toolsets":enabled,"session_reset":mutate}))
        }
        "/image" => {
            let path = args.first().ok_or("missing image")?;
            let suffix = std::path::Path::new(path)
                .extension()
                .and_then(|ext| ext.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if !matches!(
                suffix.as_str(),
                "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "tiff"
            ) {
                return Err("unsupported image");
            }
            host.local_command(name, &args)
        }
        _ => host.local_command(name, &args),
    }
}

pub fn print_session_diff(result: &Value, stat_only: bool) -> Result<Value, &'static str> {
    if result["success"] != true {
        return Err("could not generate diff");
    }
    let stat = result["stat"].as_str().unwrap_or("");
    let diff = result["diff"].as_str().unwrap_or("");
    let empty = result["empty"] == true || (stat.is_empty() && diff.is_empty());
    let lines = result["diff_lines"].as_u64().unwrap_or(0);
    Ok(json!({"empty":empty,"stat":if empty {""} else {stat},
        "diff":if stat_only || empty {""} else {diff},
        "diff_lines":if stat_only || empty {0} else {lines}}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoted_arguments_and_incomplete_quotes() {
        assert_eq!(
            shlex_args("/tools enable 'a b' c\\ d"),
            ["enable", "a b", "c d"]
        );
        assert_eq!(shlex_args("/tools disable 'a"), ["disable", "'a"]);
        assert_eq!(command_arg(" /copy   12  "), "12");
    }

    #[test]
    fn latest_text_skips_tool_only_responses() {
        let rows = [
            json!({"role":"assistant","content":"first"}),
            json!({"role":"assistant","content":[{"type":"tool_use","text":"hidden"}]}),
        ];
        assert_eq!(select_copy(&rows, "/copy"), Ok((1, String::from("first"))));
        assert!(select_copy(&rows, "/copy 2").is_err());
        assert!(select_copy(&rows, "/copy 0").is_err());
    }

    #[test]
    fn denied_stop_has_no_side_effect() {
        assert!(handle_stop_command(false, None, || panic!()).is_err());
        let result = json!({"success":true,"stat":"one","diff":"body","diff_lines":3});
        assert_eq!(print_session_diff(&result, true).unwrap()["diff"], "");
    }
}
