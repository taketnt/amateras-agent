//! Interpret a stored terminal result without initiating another turn.
use serde_json::Value;
pub const FORGOTTEN_REPLY_PREFIX: &str = "[no final reply; their last message this turn:] ";
pub const OWNER_STOPPED_ERROR:&str="The gateway stopped or restarted mid-turn. Some steps may have run, so this turn will not run again.";
pub const NO_REPLY_MARKER: &str = "[no reply needed]";
pub fn owner_stopped(result: &Value) -> bool {
    matches!(
        result["interrupt_message"].as_str(),
        Some("Gateway shutting down" | "Gateway restarting")
    )
}
pub fn intentional_silence(s: &str) -> bool {
    matches!(
        s.trim()
            .trim_matches(['.', '*', '\x60'])
            .trim()
            .to_uppercase()
            .as_str(),
        "[SILENT]"
            | "SILENT"
            | "NO_REPLY"
            | "NO REPLY"
            | "[静默]"
            | "静默"
            | "[沉默]"
            | "沉默"
            | "[审核]"
    )
}
pub fn visible_reply(text: &str) -> &str {
    if intentional_silence(text) {
        return "";
    }
    if let Some((body, last)) = text.trim_end().rsplit_once('\n') {
        if intentional_silence(last) {
            return body.trim_end();
        }
    }
    text
}
fn reply_attempt(call: &Value, sender: &str) -> Option<String> {
    let f = &call["function"];
    if f["name"] != "message_agent" || sender.is_empty() {
        return None;
    }
    let args: Value = serde_json::from_str(f["arguments"].as_str()?).ok()?;
    if args["target"]
        .as_str()?
        .trim()
        .trim_start_matches('@')
        .to_lowercase()
        != sender
    {
        return None;
    }
    args["message"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}
pub fn last_words(messages: &[Value], sender: &str) -> Option<String> {
    for m in messages.iter().rev().filter(|m| m["role"] == "assistant") {
        if let Some(calls) = m["tool_calls"].as_array() {
            if let Some(s) = calls.iter().rev().find_map(|c| reply_attempt(c, sender)) {
                return Some(s);
            }
        }
        if let Some(s) = m["content"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !intentional_silence(s))
        {
            return Some(s.into());
        }
    }
    None
}
pub fn forgotten_reply(result: &Value, record: &Value) -> Option<String> {
    if record["author"]["is_bot"] != true || record["message"].as_str()?.contains(NO_REPLY_MARKER) {
        return None;
    }
    let sender = record["author"]["name"]
        .as_str()
        .unwrap_or("")
        .to_lowercase();
    let messages = result["messages"].as_array()?;
    let start = messages
        .iter()
        .rposition(|m| m["role"] == "user")
        .map_or(0, |n| n + 1);
    last_words(&messages[start..], &sender).map(|s| format!("{FORGOTTEN_REPLY_PREFIX}{s}"))
}

crate::native::inputs::fields! {
    Args {
        message || "",
        target || "",
    }
    Message {
        content,
        role,
        tool_calls || [],
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Function {
        arguments,
        name,
    }
    Record {
        message || "",
    }
    Result {
        interrupt_message,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Saved {
        messages || [],
    }
}

crate::native::inputs::checks! {
    Function {
        name_is_not_message_agent ["name"] ne => "message_agent",
    }
    Message {
        role_is_not_assistant ["role"] ne => "assistant",
    }
}

crate::native::inputs::normalized! {
    Args {
        message_strip ["message"] trim true true => "",
        target_strip ["target"] trim true true => "",
    }
}
