//! Only explicitly declassified fields may cross the host boundary.
use serde_json::{json, Value};
pub const DEFAULT_BLOCK_MESSAGE: &str = "Blocked by shell hook.";
pub const MAX_INPUT: usize = 1024 * 1024;
pub const MAX_OUTPUT: usize = 400_004;
pub struct Payload<'a> {
    pub tool_name: Option<&'a str>,
    pub args: &'a Value,
    pub session_id: &'a str,
    pub parent_session_id: &'a str,
    pub cwd: &'a str,
    pub profile: &'a str,
    pub extra: &'a Value,
    pub kanban_task_id: Option<&'a str>,
}
impl Payload<'_> {
    pub fn session(&self) -> &str {
        if self.session_id.is_empty() {
            self.parent_session_id
        } else {
            self.session_id
        }
    }
}
pub(super) fn public_fields(v: &Value) -> bool {
    match v {
        Value::Array(a) => a.iter().all(public_fields),
        Value::Object(o) => o.iter().all(|(k, v)| {
            let name = k.to_ascii_lowercase().replace(['-', '_'], "");
            ![
                "auth",
                "password",
                "passwd",
                "secret",
                "apikey",
                "token",
                "cookie",
                "credential",
                "privatekey",
                "headers",
                "environment",
            ]
            .iter()
            .any(|part| name.contains(*part))
                && name != "env"
                && public_fields(v)
        }),
        Value::String(s) => {
            !s.contains('\0')
                && !s.to_ascii_lowercase().contains("bearer ")
                && !s.contains("PRIVATE KEY")
        }
        _ => true,
    }
}
pub fn serialize_payload(event: &str, input: &Payload<'_>) -> Result<String, &'static str> {
    let mut extra = input.extra.as_object().cloned().unwrap_or_default();
    for k in ["tool_name", "args", "session_id", "parent_session_id"] {
        extra.remove(k);
    }
    extra.insert("kanban_task_id".into(), json!(input.kanban_task_id));
    let data = json!({"hook_event_name":event,"tool_name":input.tool_name,"tool_input":input.args.as_object(),
        "session_id":input.session(),"cwd":input.cwd,"profile":input.profile,"extra":extra});
    if !public_fields(&data) {
        return Err("private hook input");
    }
    let s = data.to_string();
    if s.len() > MAX_INPUT {
        return Err("oversized hook input");
    }
    Ok(s)
}
pub fn is_json_object(text: &str) -> bool {
    text.len() <= MAX_OUTPUT && serde_json::from_str::<Value>(text).is_ok_and(|v| v.is_object())
}
pub fn parse_response(event: &str, stdout: &str) -> Option<Value> {
    if stdout.len() > MAX_OUTPUT {
        return None;
    }
    let data: Value = serde_json::from_str(stdout.trim()).ok()?;
    if !data.is_object() || !public_fields(&data) {
        return None;
    }
    let text = |k: &str| data[k].as_str().filter(|v| !v.is_empty());
    let dialects = [
        ("action", "message", "reason", "args"),
        ("decision", "reason", "message", "tool_input"),
    ];
    if matches!(event, "pre_tool_call" | "pre_llm_call") {
        for (key, a, b, _) in dialects {
            if data[key] == "block" {
                return Some(
                    json!({"action":"block","message":text(a).or_else(||text(b)).unwrap_or(DEFAULT_BLOCK_MESSAGE)}),
                );
            }
        }
    }
    if event == "pre_tool_call" {
        for (key, _, _, args) in dialects {
            if data[key] == "modify" && data[args].is_object() {
                return Some(json!({"action":"modify","args":data[args]}));
            }
        }
        // A hook cannot grant permission to run a tool.
        return None;
    }
    if event == "pre_verify" {
        let action = text("action")
            .or_else(|| text("decision"))?
            .trim()
            .to_ascii_lowercase();
        let message = text("message").or_else(|| text("reason"))?.trim();
        return (matches!(action.as_str(), "block" | "continue") && !message.is_empty())
            .then(|| json!({"action":"continue","message":message}));
    }
    text("context")
        .filter(|s| !s.trim().is_empty())
        .map(|s| json!({"context":s}))
}
crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        action,
        context,
        decision || "",
        message,
        reason,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Data {
        action_or_decision ["action", "decision"],
        message_or_reason ["message", "reason"],
    }
    Kwargs {
        session_id_or_parent_session_id ["session_id", "parent_session_id"],
    }
}

crate::native::inputs::assign! {
    Extra {
        set_kanban_task_id ["kanban_task_id"],
    }
}

crate::native::inputs::checks! {
    Data {
        action_is_approve ["action"] eq => "approve",
    }
}

crate::native::inputs::normalized! {
    Data {
        decision_strip_lower ["decision"] trim_lower false true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn block_precedes_rewrite() {
        let result = parse_response(
            "pre_tool_call",
            r#"{"action":"modify","args":{},"decision":"block","reason":"no"}"#,
        )
        .unwrap();
        assert_eq!(result["message"], "no");
        assert!(parse_response("pre_tool_call", r#"{"action":"approve"}"#).is_none());
    }
}
