//! Project completed Codex items into transcript rows. Only public summaries
//! of reasoning items may be retained.
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
pub fn deterministic_call_id(kind: &str, id: &str) -> String {
    if id.is_empty() {
        format!(
            "codex_{kind}_{}",
            &format!("{:x}", Sha256::digest(kind))[..16]
        )
    } else {
        format!("codex_{kind}_{id}")
    }
}
fn text<'a>(item: &'a Value, key: &str, default: &'a str) -> &'a str {
    item[key]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or(default)
}
fn args(v: &Value) -> Value {
    if v.is_null() {
        json!({})
    } else if v.is_object() {
        v.clone()
    } else {
        json!({"arguments":v})
    }
}
fn bounded(v: &Value, n: usize) -> String {
    v.to_string().chars().take(n).collect()
}
#[derive(Default, Debug)]
pub struct ProjectionResult {
    pub messages: Vec<Value>,
    pub is_tool_iteration: bool,
    pub final_text: Option<String>,
}
#[derive(Default)]
pub struct CodexEventProjector {
    summaries: Vec<String>,
    completed: HashSet<(String, String)>,
    anonymous: usize,
}
impl CodexEventProjector {
    fn assistant(&mut self, content: Value) -> Value {
        let mut row = json!({"role":"assistant","content":content});
        if !self.summaries.is_empty() {
            row["reasoning"] = json!(self.summaries.join("\n"));
            self.summaries.clear()
        }
        row
    }
    pub fn project(&mut self, note: &Value) -> ProjectionResult {
        let mut out = ProjectionResult::default();
        if note["method"] != "item/completed" {
            return out;
        }
        let item = &note["params"]["item"];
        let kind = text(item, "type", "");
        let id = text(item, "id", "");
        if kind.is_empty() || (!id.is_empty() && !self.completed.insert((kind.into(), id.into()))) {
            return out;
        }
        let (key, name, arguments, content): (String, String, Value, String) = match kind {
            "agentMessage" => {
                let s = text(item, "text", "");
                out.messages.push(self.assistant(json!(s)));
                out.final_text = Some(s.into());
                return out;
            }
            "reasoning" => {
                self.summaries.extend(
                    item["summary"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|v| v.as_str().or_else(|| v["text"].as_str()))
                        .map(str::to_owned),
                );
                return out;
            }
            "userMessage" => {
                let body = item["content"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|p| p["text"].as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                out.messages.push(json!({"role":"user","content":body}));
                return out;
            }
            "commandExecution" => {
                let output = text(item, "aggregatedOutput", "");
                let content = if item["exitCode"].is_null() {
                    output.into()
                } else {
                    json!({"output":output,"exit_code":item["exitCode"]}).to_string()
                };
                (
                    "exec".into(),
                    "exec_command".into(),
                    json!({"command":text(item,"command",""),"cwd":text(item,"cwd","")}),
                    content,
                )
            }
            "fileChange" => {
                let changes = item["changes"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|c| {
                        json!({
                            "kind":text(&c["kind"],"type","update"),"path":text(c,"path","")
                        })
                    })
                    .collect::<Vec<_>>();
                let status = format!(
                    "apply_patch status={}, {} change(s)",
                    text(item, "status", "unknown"),
                    changes.len()
                );
                (
                    "apply_patch".into(),
                    "apply_patch".into(),
                    json!({"changes":changes}),
                    status,
                )
            }
            "mcpToolCall" => {
                let server = text(item, "server", "mcp");
                let tool = text(item, "tool", "unknown");
                let content = if !item["error"].is_null() {
                    format!("[error] {}", bounded(&item["error"], 1000))
                } else if item["result"].is_null() {
                    String::new()
                } else {
                    bounded(&item["result"], 4000)
                };
                (
                    format!("mcp__{server}__{tool}"),
                    format!("mcp.{server}.{tool}"),
                    args(&item["arguments"]),
                    content,
                )
            }
            "dynamicToolCall" => {
                let tool = text(item, "tool", "unknown");
                let content = if item["contentItems"]
                    .as_array()
                    .is_some_and(|a| !a.is_empty())
                {
                    bounded(&item["contentItems"], 4000)
                } else {
                    format!("success={}", item["success"])
                };
                (
                    format!("dyn_{tool}"),
                    tool.into(),
                    args(&item["arguments"]),
                    content,
                )
            }
            "webSearch" => {
                let mut result = json!({"provider":"codex"});
                if item["status"].is_string() {
                    result["status"] = item["status"].clone()
                }
                (
                    "web_search".into(),
                    "web_search".into(),
                    json!({"query":text(item,"query","")}),
                    result.to_string(),
                )
            }
            _ => {
                out.messages
                    .push(json!({"role":"assistant","content":format!("[codex {kind}]")}));
                return out;
            }
        };
        let mut call_id = deterministic_call_id(&key, id);
        if id.is_empty() {
            self.anonymous += 1;
            call_id.push_str(&format!("_{}", self.anonymous))
        }
        let mut row = self.assistant(Value::Null);
        row["tool_calls"] = json!([{"id":call_id,"type":"function","function":{"name":name,"arguments":arguments.to_string()}}]);
        out.messages.push(row);
        let mut result = json!({"role":"tool","tool_call_id":call_id,"content":content});
        if matches!(
            item["status"].as_str(),
            Some("inProgress" | "interrupted" | "unknown")
        ) {
            result["effect_disposition"] = json!("unknown")
        }
        out.messages.push(result);
        out.is_tool_iteration = true;
        out
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    ProjectionResult {
        messages => [],
        is_tool_iteration => false,
        final_text => null,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Item {
        aggregated_output ["aggregatedOutput"] || "",
        arguments,
        changes || [],
        command || "",
        content || [],
        content_items ["contentItems"] || [],
        cwd || "",
        error,
        exit_code ["exitCode"],
        id || "",
        query || "",
        result,
        server || "mcp",
        success,
        summary || [],
        text || "",
        tool || "unknown",
        type_field ["type"] || "",
    }
}

crate::native::inputs::required! {
    Fragment {
        text,
    }
    Item {
        status,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Fragment {
        text ["text"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Change {
        kind || {},
        path || "",
    }
    Fragment {
        text || "",
        type_field ["type"],
    }
    Notification {
        method => "",
        params => {},
    }
}

crate::native::inputs::assign! {
    Msg {
        set_reasoning ["reasoning"],
    }
    Result {
        set_status ["status"],
    }
}

crate::native::inputs::checks! {
    Fragment {
        type_is_text ["type"] eq => "text",
    }
    Item {
        has_status ["status"] truthy,
    }
}
