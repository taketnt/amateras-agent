pub use super::think_scrubber::strip_think_blocks;
use serde_json::{json, Value};
pub fn merge_user_content(previous: &Value, current: &Value) -> Option<Value> {
    if let (Some(a), Some(b)) = (previous.as_str(), current.as_str()) {
        return Some(
            format!(
                "{a}{}{b}",
                if a.is_empty() || b.is_empty() {
                    ""
                } else {
                    "\n\n"
                }
            )
            .into(),
        );
    }
    let mut parts = Vec::new();
    for side in [previous, current] {
        match side {
            Value::Array(a) => parts.extend_from_slice(a),
            Value::String(s) => {
                if !s.is_empty() {
                    parts.push(json!({"type":"text","text":s}))
                }
            }
            _ => return None,
        }
    }
    Some(Value::Array(parts))
}
pub fn drop_thinking_only_and_merge_users(
    messages: &[Value],
    nudge: Option<&str>,
    thinking_only: impl Fn(&Value) -> bool,
    merge_metadata: impl Fn(&mut Value, &Value),
) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    for row in messages {
        let user = row["role"] == "user";
        if (user && nudge.is_some_and(|s| row["content"] == s))
            || (row["role"] == "assistant" && thinking_only(row))
        {
            continue;
        }
        if let Some(last) = out.last_mut().filter(|m| user && m["role"] == "user") {
            if let Some(body) = merge_user_content(&last["content"], &row["content"]) {
                merge_metadata(last, row);
                last["content"] = body;
                continue;
            }
        }
        out.push(row.clone())
    }
    out
}
pub fn cache_ttl_means_disabled(ttl: &Value) -> bool {
    ttl.is_null()
        || ttl == false
        || ttl.as_str().is_some_and(|s| {
            matches!(
                s.to_ascii_lowercase().as_str(),
                "off" | "false" | "disabled" | "no" | "none"
            )
        })
}
pub fn prompt_caching_disabled_from_config(cfg: &Value) -> bool {
    cfg["prompt_caching"]
        .get("cache_ttl")
        .is_some_and(cache_ttl_means_disabled)
}

use crate::session_rules::turns::{
    coalesce_tool_call_id, tool_call_id_variants, tool_result_id_variants,
};

const CORRUPTION: &str = "[Tool call arguments were corrupted in this session and have been dropped to keep the conversation alive.]";

fn mark_result(row: &mut Value) {
    let content = &mut row["content"];
    match content {
        Value::String(s) if s.starts_with(CORRUPTION) => return,
        Value::String(s) if !s.is_empty() => s.insert_str(0, &format!("{CORRUPTION}\n")),
        Value::String(_) | Value::Null => *content = json!(CORRUPTION),
        // Keep image parts structured so the destination's image policy still applies.
        Value::Array(parts) => {
            if parts.first().is_some_and(|p| p["text"] == CORRUPTION) {
                return;
            }
            parts.insert(0, json!({"type":"text","text":CORRUPTION}));
        }
        v if v["_multimodal"] == true && v["content"].is_array() => {
            let summary = super::tool_dispatch_helpers::trajectory_content(v);
            *v = json!(format!(
                "{CORRUPTION}\n{}",
                summary.as_str().unwrap_or_default()
            ));
        }
        v => *v = json!(format!("{CORRUPTION}\n{v}")),
    }
    invalidate_replay(row);
}

fn invalidate_replay(row: &mut Value) {
    if let Some(map) = row.as_object_mut() {
        for key in [
            "_db_persisted",
            "_db_row_snapshot",
            "api_content",
            "codex_message_items",
            "anthropic_content_blocks",
            "bedrock_content_blocks",
        ] {
            map.remove(key);
        }
    }
}

/// Repairs historical calls only. Empty arguments are normalized without
/// counting them as corruption. Never execute a repaired call or log its body.
pub fn sanitize_tool_call_arguments(rows: &mut Vec<Value>) -> usize {
    let mut repaired = 0;
    let mut i = 0;
    while i < rows.len() {
        let (prev, tail) = rows.split_at_mut(i + 1);
        let row = &mut prev[i];
        i += 1;
        if row["role"] != "assistant" {
            continue;
        }
        let Some(calls) = row.get_mut("tool_calls").and_then(Value::as_array_mut) else {
            continue;
        };
        let mut changed = false;
        let mut missing = Vec::new();
        for call in calls {
            if !call["function"].is_object() {
                continue;
            }
            let args = &call["function"]["arguments"];
            let corrupt = match args {
                Value::Null => false,
                Value::String(s) if s.trim().is_empty() => false,
                Value::String(s) if serde_json::from_str::<Value>(s).is_err() => true,
                _ => continue,
            };
            call["function"]["arguments"] = json!("{}");
            changed = true;
            if !corrupt {
                continue;
            }
            repaired += 1;
            let ids = tool_call_id_variants(call);
            if let Some(result) = tail
                .iter_mut()
                .take_while(|r| r["role"] == "tool")
                .find(|r| !ids.is_disjoint(&tool_result_id_variants(&r["tool_call_id"])))
            {
                mark_result(result);
            } else {
                let id = coalesce_tool_call_id(call);
                let name = call["function"]["name"].as_str().unwrap_or_default();
                if !id.is_empty() && missing.iter().any(|r: &Value| r["tool_call_id"] == id) {
                    continue;
                }
                missing.push(json!({"role":"tool","name":name,"tool_name":name,"tool_call_id":(!id.is_empty()).then_some(id),"content":CORRUPTION}));
            }
        }
        if changed {
            invalidate_replay(row);
        }
        if !missing.is_empty() {
            rows.splice(i..i, missing);
        }
    }
    repaired
}

use super::{
    tool_dispatch_helpers::trajectory_content,
    trajectory::{convert_scratchpad_to_think, redact_trajectory_value, text, Redactor},
};

fn encoded_block(mut item: Value, redact: &Redactor<'_>) -> Result<String, String> {
    redact_trajectory_value(&mut item, redact)?;
    // A literal closing tag in a JSON string must not terminate the block.
    Ok(item.to_string().replace('<', "\\u003c"))
}

fn trajectory_assistant(
    row: &Value,
    calls: &[Value],
    redact: &Redactor<'_>,
) -> Result<String, String> {
    let mut body = String::new();
    if let Some(reason) = row["reasoning"].as_str().filter(|s| !s.trim().is_empty()) {
        body.push_str(&format!("<think>\n{}\n</think>\n", text(reason, redact)?));
    }
    let content = trajectory_content(&row["content"]);
    let raw = match &content {
        Value::Array(parts) => parts
            .iter()
            .filter_map(|p| p.as_str().or_else(|| p["text"].as_str()))
            .collect::<String>(),
        v => v.as_str().unwrap_or_default().to_owned(),
    };
    if calls.is_empty() || !raw.trim().is_empty() {
        body.push_str(&convert_scratchpad_to_think(&text(&raw, redact)?));
        if !calls.is_empty() {
            body.push('\n');
        }
    }
    if !body.contains("<think>") {
        body.insert_str(0, "<think>\n</think>\n");
    }
    for call in calls {
        let f = &call["function"];
        let Some(name) = f["name"].as_str() else {
            continue;
        };
        let args = match &f["arguments"] {
            Value::String(s) => serde_json::from_str::<Value>(s).unwrap_or_else(|_| json!({})),
            Value::Null => json!({}),
            v => v.clone(),
        };
        let block = encoded_block(json!({"name":name,"arguments":args}), redact)?;
        body.push_str(&format!("<tool_call>\n{block}\n</tool_call>\n"));
    }
    Ok(body.trim().to_owned())
}

fn trajectory_response(
    row: &Value,
    call: Option<&Value>,
    redact: &Redactor<'_>,
) -> Result<String, String> {
    let name = call
        .and_then(|c| c["function"]["name"].as_str())
        .unwrap_or("unknown");
    let mut content = trajectory_content(&row["content"]);
    if let Some(raw) = content
        .as_str()
        .filter(|s| s.trim_start().starts_with(['{', '[']))
    {
        if let Ok(parsed) = serde_json::from_str::<Value>(raw) {
            content = trajectory_content(&parsed);
        }
    }
    let block = encoded_block(
        json!({"tool_call_id":row["tool_call_id"].as_str().unwrap_or_default(),"name":name,"content":content}),
        redact,
    )?;
    Ok(format!("<tool_response>\n{block}\n</tool_response>"))
}

/// The first history row is the original query, supplied separately here.
/// Contiguous tool responses form a single training turn.
pub fn convert_to_trajectory_format(
    history: &[Value],
    query: &str,
    tools: &[Value],
    redact: &Redactor<'_>,
) -> Result<Vec<Value>, String> {
    let definitions = tools
        .iter()
        .map(|tool| encoded_block(tool.clone(), redact))
        .collect::<Result<Vec<_>, _>>()?
        .join("\n");
    let prompt=format!("You may call one or more functions to assist the user. If none are relevant, answer directly. Do not guess missing arguments. Available functions:\n<tools>\n{definitions}\n</tools>\nFor each call, put a JSON object with a string name and an arguments object inside <tool_call> </tool_call>. Results appear inside <tool_response> </tool_response>.");
    let mut turns = vec![
        json!({"from":"system","value":prompt}),
        json!({"from":"human","value":text(query,redact)?}),
    ];
    let mut i = 1;
    while let Some(row) = history.get(i) {
        i += 1;
        match row["role"].as_str() {
            Some("user") => {
                let mut value = trajectory_content(&row["content"]);
                redact_trajectory_value(&mut value, redact)?;
                turns.push(json!({"from":"human","value":value}));
            }
            Some("assistant") => {
                let calls = row["tool_calls"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or_default();
                let body = trajectory_assistant(row, calls, redact)?;
                turns.push(json!({"from":"gpt","value":body}));
                if calls.is_empty() {
                    continue;
                }
                let mut responses = Vec::new();
                while let Some(result) = history.get(i).filter(|m| m["role"] == "tool") {
                    responses.push(trajectory_response(
                        result,
                        calls.get(responses.len()),
                        redact,
                    )?);
                    i += 1;
                }
                if !responses.is_empty() {
                    turns.push(json!({"from":"tool","value":responses.join("\n")}));
                }
            }
            _ => {}
        }
    }
    Ok(turns)
}

#[cfg(test)]
mod repair_tests {
    use super::*;
    fn call(id: &str, args: Value) -> Value {
        json!({"id":id,"function":{"name":"find","arguments":args}})
    }
    fn batch(calls: Vec<Value>) -> Value {
        json!({"role":"assistant","tool_calls":calls,"_db_persisted":true,"api_content":"old"})
    }
    fn result(id: &str, content: Value) -> Value {
        json!({"role":"tool","tool_call_id":id,"_db_persisted":true,"content":content})
    }
    #[test]
    fn empty_arguments_do_not_create_results() {
        let mut rows = vec![batch(vec![
            call("a", Value::Null),
            call("b", json!(" \n")),
            json!({"function":{"name":"f"}}),
        ])];
        assert_eq!(sanitize_tool_call_arguments(&mut rows), 0);
        assert_eq!(rows.len(), 1);
        for item in rows[0]["tool_calls"].as_array().unwrap() {
            assert_eq!(item["function"]["arguments"], "{}");
        }
        assert!(rows[0].get("_db_persisted").is_none());
    }
    #[test]
    fn valid_json_and_non_assistant_rows_untouched() {
        let mut rows = vec![
            batch(vec![
                call("a", json!("[true]")),
                call("b", json!({"a":1})),
                call("c", json!("null")),
                Value::Null,
            ]),
            json!({"role":"user","tool_calls":[call("a",json!("{"))]}),
        ];
        let before = rows.clone();
        assert_eq!(sanitize_tool_call_arguments(&mut rows), 0);
        assert_eq!(rows, before);
    }
    #[test]
    fn existing_composite_result_marked_once() {
        let mut rows = vec![
            batch(vec![call("a|item", json!("{"))]),
            result("item", json!("ok")),
        ];
        assert_eq!(sanitize_tool_call_arguments(&mut rows), 1);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1]["content"], format!("{CORRUPTION}\nok"));
        assert!(rows[1].get("_db_persisted").is_none());
        assert!(rows[0].get("api_content").is_none());
        let saved = rows.clone();
        assert_eq!(sanitize_tool_call_arguments(&mut rows), 0);
        assert_eq!(saved, rows);
        rows[0]["tool_calls"][0]["function"]["arguments"] = json!("bad");
        assert_eq!(sanitize_tool_call_arguments(&mut rows), 1);
        assert_eq!(saved, rows);
    }
    #[test]
    fn missing_results_before_existing_in_call_order() {
        let mut first = call("item", json!("{"));
        first["call_id"] = json!("a|item");
        let mut rows = vec![
            batch(vec![first, call("b", json!("bad")), call("c", json!("{}"))]),
            result("c", json!("ok")),
        ];
        assert_eq!(sanitize_tool_call_arguments(&mut rows), 2);
        for (row, id) in rows[1..].iter().zip(["a", "b", "c"]) {
            assert_eq!(row["tool_call_id"], id);
        }
        assert_eq!(rows[1]["tool_name"], "find");
        assert_eq!(rows[3]["content"], "ok");
    }
    #[test]
    fn unrelated_turn_is_a_boundary() {
        let mut rows = vec![
            batch(vec![call("a", json!("bad"))]),
            json!({"role":"user"}),
            result("a", json!("other")),
        ];
        sanitize_tool_call_arguments(&mut rows);
        assert_eq!(rows[1]["content"], CORRUPTION);
        assert_eq!(rows[3]["content"], "other");
    }
    #[test]
    fn aliases_do_not_cross_batches_or_guess_ambiguous_ids() {
        let mut rows = vec![
            batch(vec![
                json!({"id":"a","call_id":"both"}),
                json!({"id":"b","call_id":"both"}),
                json!({"call_id":"single"}),
            ]),
            result("both", json!("ok")),
            json!({"role":"user"}),
            result("a|other", json!("late")),
        ];
        crate::agent::request_tool_rows::align_result_ids(&mut rows);
        assert_eq!(rows[0]["tool_calls"][2]["id"], "single");
        assert_eq!(rows[1]["tool_call_id"], "both");
        assert_eq!(rows[3]["tool_call_id"], "a|other");
    }
    #[test]
    fn keep_image_parts_available_for_routing() {
        let image = json!({"type":"image_url","image_url":{"url":"data:image/png;base64,AAAA"}});
        let mut rows = vec![
            batch(vec![call("a", json!("{"))]),
            result("a", json!([image])),
        ];
        sanitize_tool_call_arguments(&mut rows);
        assert_eq!(rows[1]["content"][0]["text"], CORRUPTION);
        assert_eq!(rows[1]["content"][1], image);
    }
    #[test]
    fn multimodal_marker_does_not_stringify_bytes() {
        let mut rows = vec![
            batch(vec![call("a", json!("{"))]),
            result(
                "a",
                json!({"_multimodal":true,"content":[{"type":"image","data":"hidden"}],"text_summary":"summary"}),
            ),
        ];
        sanitize_tool_call_arguments(&mut rows);
        assert_eq!(rows[1]["content"], format!("{CORRUPTION}\nsummary"));
    }
}
