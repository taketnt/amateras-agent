//! Convert a terminal Responses envelope into auxiliary chat output, without inferring tools from text.
use serde_json::{json, Value};

#[derive(Clone, Debug)]
pub struct CodexFinalResponse {
    pub text_parts: Vec<String>,
    pub tool_calls: Vec<Value>,
    pub usage: Option<Value>,
    pub finish_reason: &'static str,
}

fn get(v: &Value) -> &str {
    v.as_str().unwrap_or_default().trim()
}
fn lower(v: &Value) -> String {
    get(v).to_ascii_lowercase()
}

pub fn parse_codex_final_response(response: &Value) -> Result<CodexFinalResponse, String> {
    let status = lower(&response["status"]);
    if matches!(status.as_str(), "failed" | "cancelled") {
        return Err(format!("Responses API {status}"));
    }
    let mut incomplete = matches!(status.as_str(), "queued" | "in_progress" | "incomplete");
    let mut calls = Vec::new();
    let mut parts = Vec::new();
    let mut commentary = false;
    let mut final_answer = false;
    let mut reasoning = false;
    for (i, item) in response["output"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
    {
        let unfinished = matches!(
            lower(&item["status"]).as_str(),
            "queued" | "in_progress" | "incomplete"
        );
        let kind = get(&item["type"]);
        incomplete |= unfinished
            && matches!(
                kind,
                "message" | "function_call" | "reasoning" | "compaction"
            );
        match kind {
            "message" => {
                match lower(&item["phase"]).as_str() {
                    "commentary" | "analysis" => {
                        commentary = true;
                        continue;
                    }
                    "final_answer" | "final" => final_answer = true,
                    _ => {}
                }
                let content = &item["content"];
                let text = if let Some(text) = content.as_str() {
                    text.to_owned()
                } else {
                    content
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|v| {
                            v.as_str()
                                .or_else(|| v["text"].as_str())
                                .or_else(|| v["refusal"].as_str())
                        })
                        .collect::<String>()
                };
                if !text.trim().is_empty() {
                    parts.push(text.trim().to_owned());
                }
            }
            "function_call" | "custom_tool_call" if !unfinished => {
                let field = if kind == "custom_tool_call" {
                    "input"
                } else {
                    "arguments"
                };
                let arguments = item
                    .get(field)
                    .map(|v| {
                        v.as_str()
                            .map(str::to_owned)
                            .unwrap_or_else(|| v.to_string())
                    })
                    .unwrap_or_else(|| "{}".into());
                let id = ["call_id", "id"]
                    .iter()
                    .map(|k| get(&item[*k]))
                    .find(|v| !v.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("call_{i}"));
                calls.push(json!({"id":id,"call_id":id,"response_item_id":item["id"],"type":"function",
                    "function":{"name":get(&item["name"]),"arguments":arguments},"_codex_output_index":i}));
            }
            "reasoning" => reasoning = true,
            _ => {}
        }
    }
    if status == "incomplete"
        && lower(&response["incomplete_details"]["reason"]) == "reasoning_deadline_exceeded"
    {
        calls.clear();
    }
    if parts.is_empty() && (final_answer || !commentary) {
        let fallback = get(&response["output_text"]);
        if !fallback.is_empty() {
            parts.push(fallback.to_owned());
        }
    }
    let finish_reason = if !calls.is_empty() {
        "tool_calls"
    } else if incomplete || (commentary && !final_answer) || (reasoning && parts.is_empty()) {
        "length"
    } else {
        "stop"
    };
    let usage = response["usage"].as_object().filter(|u|!u.is_empty()).map(|u| {
        let n = |k: &str|u.get(k).and_then(Value::as_u64).unwrap_or(0);
        json!({"prompt_tokens":n("input_tokens"),"completion_tokens":n("output_tokens"),"total_tokens":n("total_tokens")})
    });
    Ok(CodexFinalResponse {
        text_parts: if parts.is_empty() {
            Vec::new()
        } else {
            vec![parts.join("\n")]
        },
        tool_calls: calls,
        usage,
        finish_reason,
    })
}
