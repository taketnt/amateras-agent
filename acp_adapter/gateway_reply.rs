//! Per-admission projection of public gateway events onto ACP session updates.
use crate::gateway::session_tool_events::{bounded_args, bounded_result};
use serde_json::{json, Value};
use std::collections::BTreeMap;
#[derive(Default)]
pub struct GatewayReply {
    streamed: String,
    shown: Vec<String>,
    cut: Option<String>,
    tools: BTreeMap<String, String>,
    part: u64,
    done: bool,
}
impl GatewayReply {
    pub fn replay_gap(&mut self) {
        if self.cut.is_none() {
            self.cut = Some(self.streamed.clone());
        }
    }
    fn chunk(&self, aid: &str, text: &str) -> Value {
        json!({"sessionUpdate":"agent_message_chunk","messageId":format!("{aid}-{}",self.part),
            "content":{"type":"text","text":text}})
    }
    fn close_segment(&mut self) {
        let text = std::mem::take(&mut self.streamed);
        if !text.trim().is_empty() {
            self.shown.push(text);
        }
        self.part += 1;
    }
    pub fn final_remainder(&self, p: &Value, interrupt_prefix: &str) -> String {
        let text = p["text"].as_str().unwrap_or("");
        if text.is_empty()
            || (p["outcome"] == "cancelled"
                && !interrupt_prefix.is_empty()
                && text.starts_with(interrupt_prefix))
        {
            return String::new();
        }
        let seen = self.shown.iter().any(|s| s.trim() == text.trim());
        if p["response_reused"] == true {
            if self.cut.is_some() || p["receipt"] == true {
                if seen || text.trim() == self.streamed.trim() {
                    return String::new();
                }
            } else if !self.streamed.is_empty() || !self.shown.is_empty() {
                return String::new();
            }
        }
        if let Some(cut) = &self.cut {
            if cut.is_empty() && seen {
                return String::new();
            }
            return text
                .strip_prefix(cut.as_str())
                .map(str::to_owned)
                .unwrap_or_else(|| format!("\n\n[Recovered reply]\n{text}"));
        }
        if self.streamed.is_empty() && seen {
            return String::new();
        }
        if let Some(rest) = text.strip_prefix(self.streamed.as_str()) {
            return rest.into();
        }
        if text.trim() == self.streamed.trim() {
            String::new()
        } else {
            format!("\n\n{text}")
        }
    }
    pub fn project(
        &mut self,
        aid: &str,
        kind: &str,
        p: &Value,
        interrupt_prefix: &str,
    ) -> Vec<Value> {
        let mut out = Vec::new();
        if self.done || (self.cut.is_some() && kind != "message.complete") {
            return out;
        }
        let text = p["text"].as_str().unwrap_or("");
        match kind {
            "message.delta" if !text.is_empty() => {
                self.streamed.push_str(text);
                out.push(self.chunk(aid, text));
            }
            "message.interim" => {
                self.close_segment();
                if p["already_streamed"] != true && !text.trim().is_empty() {
                    self.shown.push(text.into());
                    out.push(self.chunk(aid, &format!("{text}\n\n")));
                    self.part += 1;
                }
            }
            "tool.start" | "tool.complete" => {
                let Some(id) = p["tool_call_id"].as_str().filter(|id| !id.is_empty()) else {
                    return out;
                };
                let name = p["tool_name"]
                    .as_str()
                    .or_else(|| p["name"].as_str())
                    .unwrap_or("tool");
                if kind == "tool.start" {
                    self.close_segment();
                    self.tools.insert(id.into(), name.into());
                    out.push(json!({"sessionUpdate":"tool_call","toolCallId":id,"title":name,"status":"in_progress",
                        "rawInput":bounded_args(&p["args"])}));
                } else {
                    let title = self.tools.remove(id).unwrap_or_else(|| name.into());
                    let error = p["is_error"] == true;
                    out.push(json!({"sessionUpdate":"tool_call_update","toolCallId":id,"title":title,
                        "status":if error{"failed"}else{"completed"},"rawOutput":bounded_result(&p["result"],error)}));
                }
            }
            "todo.updated" => {
                if let Some(todos) = p["todos"].as_array() {
                    let rows: Vec<_> = todos
                        .iter()
                        .filter_map(|t| {
                            let content = t["content"].as_str().or_else(|| t["text"].as_str())?;
                            let status = match t["status"].as_str() {
                                Some("completed") => "completed",
                                Some("in_progress") => "in_progress",
                                _ => "pending",
                            };
                            Some(json!({"content":content,"priority":"medium","status":status}))
                        })
                        .collect();
                    out.push(json!({"sessionUpdate":"plan","entries":rows}));
                }
            }
            "message.complete" => {
                let remainder = self.final_remainder(p, interrupt_prefix);
                if !remainder.is_empty() {
                    out.push(self.chunk(aid, &remainder));
                }
                for (id, name) in std::mem::take(&mut self.tools) {
                    out.push(json!({"sessionUpdate":"tool_call_update","toolCallId":id,"title":name,"status":"failed"}));
                }
                self.done = true;
            }
            _ => {}
        }
        out
    }
}

crate::native::inputs::fields! {
    Payload {
        args,
        is_error,
        name || "tool",
        outcome,
        receipt,
        response_reused,
        result,
        text,
        todos,
        tool_name,
    }
}

crate::native::inputs::required! {
    Payload {
        tool_call_id,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Payload {
        tool_name_or_name ["tool_name", "name"],
    }
}

crate::native::inputs::checks! {
    Payload {
        is_error_is_true ["is_error"] eq => true,
        outcome_is_cancelled ["outcome"] eq => "cancelled",
        response_reused_is_true ["response_reused"] eq => true,
    }
}
