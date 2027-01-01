use serde_json::Value;
fn calls(row: &Value) -> &[Value] {
    row["tool_calls"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
}
pub fn trim_snapshot_for_fork(history: &[Value]) -> &[Value] {
    let n = history
        .iter()
        .rposition(|m| m["role"] == "assistant" && calls(m).is_empty())
        .map_or(0, |i| i + 1);
    &history[..n]
}
pub fn render_history_for_side_question(history: &[Value], budget: usize) -> String {
    let mut lines = Vec::new();
    for m in history {
        let label = match m["role"].as_str() {
            Some("user") => "USER",
            Some("assistant") => "ASSISTANT",
            Some("tool") => "TOOL RESULT",
            _ => continue,
        };
        if label == "ASSISTANT" && !calls(m).is_empty() {
            let names = calls(m)
                .iter()
                .map(|t| t["function"]["name"].as_str().unwrap_or("?"))
                .collect::<Vec<_>>()
                .join(", ");
            lines.push(format!("ASSISTANT [called tools: {names}]"))
        }
        let content = &m["content"];
        let text = if let Some(raw) = content.as_str() {
            raw.into()
        } else {
            content
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|part| part["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n")
        };
        if !text.is_empty() {
            lines.push(format!(
                "{label}: {}",
                text.chars().take(2000).collect::<String>()
            ))
        }
    }
    if lines.is_empty() {
        return "(no prior conversation)".into();
    }
    let mut used = 0;
    let mut first = lines.len();
    for line in lines.iter().rev() {
        used += line.chars().count() + 1;
        if first < lines.len() && used > budget {
            break;
        }
        first -= 1;
    }
    let prefix = if first == 0 {
        ""
    } else {
        "[...older conversation omitted...]\n"
    };
    format!("{prefix}{}", lines[first..].join("\n"))
}

crate::native::inputs::fields! {
    Msg {
        role,
        tool_calls,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        error,
    }
}

pub const FORK_MAX_ITERATIONS: usize = 3;
pub const PER_MESSAGE_CHAR_CAP: usize = 2000;
pub const TRANSCRIPT_CHAR_BUDGET: usize = 24000;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Last {
        role,
        tool_calls,
    }
}

crate::native::inputs::required! {
    Msg {
        tool_calls,
    }
    Result {
        error,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Tc {
        function || {},
    }
}

crate::native::inputs::checks! {
    Last {
        role_is_assistant ["role"] eq => "assistant",
    }
}
