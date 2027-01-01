//! Replay only the persisted transcript authorized for this ACP editor.
use super::{
    events::build_plan_update_from_todo_result,
    tools::{build_tool_complete, build_tool_start, coerce_tool_args},
};
use crate::persistence::conversation::messages::{
    CONTENT_REFUSED_DISPLAY_KIND, CONTENT_REFUSED_METADATA_KEY, CONTENT_REFUSED_NOTICE,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;
pub fn flatten_history_text(value: &Value) -> String {
    if let Some(text) = value.as_str() {
        return text.trim().into();
    }
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            item.as_str().or_else(|| item["text"].as_str()).or_else(|| {
                if item["type"] == "text" {
                    item["content"].as_str()
                } else {
                    None
                }
            })
        })
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}
fn chunk(kind: &str, text: &str) -> Value {
    json!({"sessionUpdate":kind,"content":{"type":"text","text":text}})
}
pub fn history_replay_updates(history: &[Value]) -> Vec<Value> {
    let mut pending = BTreeMap::<String, (String, Value)>::new();
    let mut updates = Vec::new();
    for m in history {
        match m["role"].as_str() {
            Some(role @ ("user" | "assistant")) => {
                let user = role == "user";
                if !user {
                    let thought = ["reasoning_content", "reasoning"]
                        .iter()
                        .map(|k| flatten_history_text(&m[*k]))
                        .find(|s| !s.is_empty());
                    if let Some(t) = thought {
                        updates.push(chunk("agent_thought_chunk", &t));
                    }
                }
                let refused = user && m["display_kind"] == CONTENT_REFUSED_DISPLAY_KIND;
                let body = flatten_history_text(&m["content"]);
                if !body.is_empty() {
                    let mut msg = chunk(
                        if user {
                            "user_message_chunk"
                        } else {
                            "agent_message_chunk"
                        },
                        &body,
                    );
                    if refused {
                        msg["_meta"] = json!({"hermes":{"contentRefused":true}});
                    } else if m["_compressed_summary"] == true {
                        msg["_meta"] = json!({"hermes":{"compactionSummary":true}});
                    }
                    updates.push(msg);
                }
                if refused {
                    let meta = coerce_tool_args(&m["display_metadata"]);
                    let notice = meta[CONTENT_REFUSED_METADATA_KEY]["notice"]
                        .as_str()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or(CONTENT_REFUSED_NOTICE);
                    updates.push(chunk("agent_message_chunk", notice));
                }
                if user {
                    continue;
                }
                for call in m["tool_calls"].as_array().into_iter().flatten() {
                    let Some(id) = ["id", "call_id", "tool_call_id"]
                        .iter()
                        .find_map(|k| call[*k].as_str().map(str::trim).filter(|v| !v.is_empty()))
                    else {
                        continue;
                    };
                    let f = &call["function"];
                    let name = f["name"]
                        .as_str()
                        .or_else(|| call["name"].as_str())
                        .unwrap_or("unknown_tool");
                    let args = coerce_tool_args(
                        f.get("arguments")
                            .or_else(|| call.get("arguments"))
                            .unwrap_or(&call["args"]),
                    );
                    updates.push(build_tool_start(id, name, &args));
                    pending.insert(id.to_owned(), (name.to_owned(), args));
                }
            }
            Some("tool") => {
                let Some(id) = m["tool_call_id"]
                    .as_str()
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                else {
                    continue;
                };
                let prior = pending.remove(id);
                let Some(name) = prior
                    .as_ref()
                    .map(|(n, _)| n.as_str())
                    .or_else(|| m["tool_name"].as_str())
                    .filter(|v| !v.is_empty())
                else {
                    continue;
                };
                let result = m["content"].as_str();
                updates.push(build_tool_complete(
                    id,
                    name,
                    result,
                    prior.as_ref().map(|(_, a)| a),
                    m["is_error"] == true,
                ));
                if name == "todo" {
                    if let Some(plan) = result.and_then(build_plan_update_from_todo_result) {
                        updates.push(plan);
                    }
                }
            }
            _ => {}
        }
    }
    updates
}

crate::native::inputs::fields! {
    Message {
        content,
        display_kind,
        display_metadata,
        role || "",
        tool_call_id || "",
        tool_calls,
        tool_name || "",
    }
    ToolCall {
        args || {},
        arguments,
        call_id,
        function,
        id,
        name || "unknown_tool",
        tool_call_id || "",
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        notice,
    }
    Function {
        arguments,
        name,
    }
    Item {
        content,
        text,
        type_field ["type"],
    }
}

crate::native::inputs::required! {
    Item {
        content,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    ToolCall {
        arguments_or_args ["arguments", "args"],
        id_or_call_id_or_tool_call_id ["id", "call_id", "tool_call_id"],
    }
}

crate::native::inputs::checks! {
    Item {
        type_is_text ["type"] eq => "text",
    }
}

crate::native::inputs::normalized! {
    Message {
        tool_call_id_strip ["tool_call_id"] trim true true => "",
        tool_name_strip ["tool_name"] trim true true => "",
    }
}
