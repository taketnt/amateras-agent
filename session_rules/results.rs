//! Reduce settled turn results without changing the live conversation.
use serde_json::{json, Value};
use std::collections::HashSet;

fn user(m: &Value) -> bool {
    m["role"] == "user" && m["display_kind"] != "steer"
}

pub fn reanchor_current_turn_user_idx(messages: &[Value], user_message: &Value) -> Option<usize> {
    let mut fallback = None;
    for (i, m) in messages.iter().enumerate().rev() {
        if !user(m) {
            continue;
        }
        if &m["content"] == user_message {
            return Some(i);
        }
        if m["_compressed_summary"] == true
            || m["_todo_snapshot_synthetic"] == true
            || m["display_metadata"]["presentation"] == "notice"
            || m["display_kind"].as_str().is_some_and(|s| !s.is_empty())
            || m["content"]
                .as_str()
                .is_some_and(|s| s.starts_with("[CONTEXT COMPACTION — REFERENCE ONLY]"))
        {
            continue;
        }
        fallback.get_or_insert(i);
    }
    fallback
}
pub fn current_turn_user_index(result: &Value, messages: &[Value]) -> Option<usize> {
    let i = usize::try_from(result["current_turn_user_idx"].as_u64()?).ok()?;
    user(messages.get(i)?).then_some(i)
}

fn uids(m: &Value) -> impl Iterator<Item = &str> {
    m["message_uid"]
        .as_str()
        .into_iter()
        .chain(
            m["_absorbed_message_uids"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str),
        )
        .filter(|s| !s.is_empty())
}

pub fn result_turn_start(value: &Value, user_message: &Value) -> (usize, Option<usize>) {
    let messages = value["messages"].as_array().map_or(&[][..], Vec::as_slice);
    if value["failure_reason"] == "content_policy_blocked" {
        return (messages.len(), None);
    }
    if let Some(uid) = value["current_turn_message_uid"]
        .as_str()
        .filter(|s| !s.is_empty())
    {
        if let Some(i) = messages
            .iter()
            .rposition(|m| m["role"] == "user" && uids(m).any(|u| u == uid))
        {
            return (i + 1, Some(i));
        }
        let mut issued: HashSet<_> = value["current_turn_message_uids"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        issued.insert(uid);
        let start = messages
            .iter()
            .position(|m| uids(m).any(|u| issued.contains(u)))
            .unwrap_or_else(|| {
                messages.len()
                    - usize::from(messages.last().is_some_and(|m| m["role"] == "assistant"))
            });
        return (start, None);
    }
    let anchor = current_turn_user_index(value, messages)
        .or_else(|| reanchor_current_turn_user_idx(messages, user_message));
    (anchor.map_or(0, |i| i + 1), anchor)
}

pub fn without_live_turn_keys(messages: &[Value]) -> Vec<Value> {
    let mut out = messages.to_vec();
    for row in &mut out {
        if let Some(fields) = row.as_object_mut() {
            fields.remove("_merged_turn_spans");
            fields.remove("_turn_token");
        }
    }
    out
}

pub fn compact_result(result: &Value, user_message: &Value) -> Value {
    let mut out = result.clone();
    let Some(value) = out.get_mut("result").filter(|v| v.is_object()) else {
        return out;
    };
    let Some(rows) = value["messages"].as_array() else {
        value.as_object_mut().unwrap().remove("tools");
        return out;
    };
    let trim = value["_compressed"] != true && value["_messages_are_turn_suffix"] != true;
    let (start, anchor) = if trim {
        result_turn_start(value, user_message)
    } else {
        (0, None)
    };
    let messages = without_live_turn_keys(&rows[start..]);
    let row = anchor
        .map(|i| &rows[i])
        .filter(|m| {
            m["api_content"].as_array().is_some_and(|v| !v.is_empty())
                || m["api_content"].as_str().is_some_and(|s| !s.is_empty())
                || m["api_content"].as_object().is_some_and(|m| !m.is_empty())
        })
        .map(|m| json!({"role":m["role"],"content":m["content"],"api_content":m["api_content"]}));
    let obj = value.as_object_mut().unwrap();
    obj.remove("tools");
    obj.insert("messages".into(), Value::Array(messages));
    if trim {
        if let Some(row) = row {
            obj.insert("_turn_user_row".into(), row);
        }
        obj.insert("_messages_are_turn_suffix".into(), true.into());
        for key in [
            "current_turn_user_idx",
            "current_turn_message_uid",
            "current_turn_message_uids",
        ] {
            obj.remove(key);
        }
    }
    out
}

crate::native::inputs::fields! {
    Msg {
        content,
        display_kind,
        role,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        current_turn_user_idx,
        result,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Last {
        role,
    }
    LiveView {
        content,
    }
    Value {
        compressed ["_compressed"],
        current_turn_message_uid,
        current_turn_message_uids,
        failure_reason,
        messages_are_turn_suffix ["_messages_are_turn_suffix"],
    }
}

crate::native::inputs::edits! {
    Value {
        pop_current_turn_message_uid remove ["current_turn_message_uid"] => null,
        pop_current_turn_message_uids remove ["current_turn_message_uids"] => null,
        pop_current_turn_user_idx remove ["current_turn_user_idx"] => null,
        pop_tools remove ["tools"] => null,
    }
}

crate::native::inputs::assign! {
    Result {
        set_result ["result"],
    }
    Value {
        set_messages ["messages"],
        set_messages_are_turn_suffix ["_messages_are_turn_suffix"] => true,
        set_turn_user_row ["_turn_user_row"],
    }
}

crate::native::inputs::checks! {
    Last {
        role_is_assistant ["role"] eq => "assistant",
    }
    Msg {
        role_is_user ["role"] eq => "user",
    }
    Value {
        failure_reason_is_content_policy_blocked ["failure_reason"] eq => "content_policy_blocked",
        has_compressed ["_compressed"] truthy,
        has_messages_are_turn_suffix ["_messages_are_turn_suffix"] truthy,
    }
}

#[cfg(test)]
mod compatibility_tests {
    use super::*;
    #[test]
    fn surviving_turn_identity() {
        let input = json!({"result":{"current_turn_message_uid":"gone","current_turn_message_uids":["kept"],"messages":[{"role":"user","content":"same"},{"role":"assistant","_absorbed_message_uids":["kept"],"_turn_token":"tmp"},{"role":"tool"}]}});
        let out = compact_result(&input, &json!("same"));
        assert_eq!(
            out["result"]["messages"],
            json!([{"role":"assistant","_absorbed_message_uids":["kept"]},{"role":"tool"}])
        );
        assert_eq!(compact_result(&out, &Value::Null), out);
    }
}
