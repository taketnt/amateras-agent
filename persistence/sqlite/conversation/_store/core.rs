use rusqlite::{types::ValueRef, Row};
use serde_json::{json, Value};
pub const MAX_SAFE_MESSAGES: usize = 20_000;
pub const MAX_TITLE_LENGTH: usize = 100;
pub const CANONICAL_BOT_CHAT_TITLE: &str = "Bot Chat";
pub const REACTIONS_METADATA_KEY: &str = "reactions";

pub fn check_resume_limit(count: usize, limit: usize) -> Result<(), String> {
    if count > limit {
        return Err(format!("resume message limit exceeded ({count} > {limit})"));
    }
    Ok(())
}

pub fn strip_background_review_harness(rows: &mut Vec<Value>) {
    let mut previous = false;
    let mut skip = false;
    rows.retain(|row| {
        let harness = matches!(row["role"].as_str(), Some("user" | "system"))
            && row["content"].as_str().is_some_and(|s| {
                let s = s.trim_start();
                s.starts_with("Review the conversation above and update the skill library")
                    || s.starts_with("Review the conversation above and consider saving to memory")
            });
        if harness {
            skip = !previous;
            previous = true;
            return false;
        }
        previous = false;
        !std::mem::take(&mut skip) || row["role"] != "assistant"
    });
}

pub fn strip_stale_tool_call_markers(rows: &mut [Value]) -> usize {
    let mut cleared = 0;
    for row in rows {
        if row["role"] != "assistant" || row["tool_calls"].as_array().is_none_or(Vec::is_empty) {
            continue;
        }
        if let Some(name) = row["content"]
            .as_str()
            .map(str::trim)
            .and_then(|s| s.strip_prefix('['))
            .and_then(|s| s.strip_suffix(']'))
        {
            let mut bytes = name.bytes();
            if bytes
                .next()
                .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
                && bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
            {
                row["content"] = "".into();
                cleared += 1;
            }
        }
    }
    cleared
}

pub fn session_row_dict(row: &Row<'_>) -> rusqlite::Result<Value> {
    let mut data = json!({});
    for (i, name) in row.as_ref().column_names().iter().enumerate() {
        let value = match row.get_ref(i)? {
            ValueRef::Null => Value::Null,
            ValueRef::Integer(n) => n.into(),
            ValueRef::Real(n) => n.into(),
            ValueRef::Text(_) => Value::String(row.get(i)?),
            ValueRef::Blob(_) => continue,
        };
        data[*name] = value;
    }
    if let Some(map) = data.as_object_mut() {
        for key in ["system_prompt", "tool_names"] {
            if let Some(resolved) = map.remove(&format!("_{key}_resolved")) {
                if map.contains_key(key) {
                    map.insert(key.to_owned(), resolved);
                }
            }
        }
    }
    let cfg = data["model_config"]
        .as_str()
        .and_then(|s| serde_json::from_str::<Value>(s).ok())
        .unwrap_or_else(|| data["model_config"].clone());
    for key in ["_reset_from", "_branched_from"] {
        if data[key].as_str().is_none_or(str::is_empty) {
            if let Some(s) = cfg[key].as_str().map(str::trim).filter(|s| !s.is_empty()) {
                data[key] = s.into();
            }
        }
    }
    if data["fork_after_row_id"].is_null() && cfg["_fork_after_row_id"].is_u64() {
        data["fork_after_row_id"] = cfg["_fork_after_row_id"].clone();
    }
    Ok(data)
}

crate::native::patterns::compiled!(
    STALE_TOOL_CALL_MARKER_PATTERN,
    r#"\A(?:^\[[A-Za-z_][A-Za-z0-9_.-]*\]$)\z"#
);

crate::native::inputs::fields! {
    Msg {
        content,
        role,
        tool_calls,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        branched_from ["_branched_from"],
        fork_after_row_id,
        model_config,
        reset_from ["_reset_from"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        branched_from ["_branched_from"],
        fork_after_row_id ["_fork_after_row_id"],
        reset_from ["_reset_from"],
    }
}

crate::native::inputs::assign! {
    Data {
        set_branched_from ["_branched_from"],
        set_fork_after_row_id ["fork_after_row_id"],
        set_reset_from ["_reset_from"],
    }
    Msg {
        set_content ["content"] => "",
    }
}

crate::native::inputs::checks! {
    Data {
        fork_after_row_id_is_not_null ["fork_after_row_id"] ne => null,
        fork_after_row_id_is_null ["fork_after_row_id"] eq => null,
        has_branched_from ["_branched_from"] truthy,
        has_reset_from ["_reset_from"] truthy,
    }
    Msg {
        role_is_assistant ["role"] eq => "assistant",
        role_is_not_assistant ["role"] ne => "assistant",
    }
}
