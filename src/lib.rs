#![forbid(unsafe_code)]
pub mod session;
pub mod todo;
use serde_json::{json, Value};
use todo::TodoStore;

pub trait Provider {
    /// Return an assistant message (not a full completion envelope).
    fn complete(&mut self, history: &[Value]) -> Result<Value, String>;
}

#[derive(Default)]
pub struct Agent {
    pub todos: TodoStore,
    history: Vec<Value>,
}
impl Agent {
    pub fn history(&self) -> &[Value] {
        &self.history
    }
    pub fn turn(
        &mut self,
        prompt: &str,
        provider: &mut impl Provider,
        budget: usize,
    ) -> Result<String, String> {
        if budget == 0 {
            return Err("empty step budget".into());
        }
        self.history.push(json!({"role":"user","content":prompt}));
        for _ in 0..budget {
            let msg = provider.complete(&self.history)?;
            if msg["role"] != "assistant" {
                return Err("expected assistant message".into());
            }
            let calls = match &msg["tool_calls"] {
                Value::Null => &[][..],
                Value::Array(a) if a.len() <= 32 => a.as_slice(),
                _ => return Err("invalid or excessive tool calls".into()),
            };
            if calls.is_empty() {
                let text = msg["content"]
                    .as_str()
                    .ok_or("missing assistant content")?
                    .to_owned();
                self.history.push(msg);
                return Ok(text);
            }
            let mut ids = std::collections::HashSet::new();
            for c in calls {
                let id = c["id"].as_str().ok_or("missing call id")?;
                if id.is_empty()
                    || !ids.insert(id)
                    || c["type"] != "function"
                    || !c["function"]["name"].is_string()
                {
                    return Err("invalid tool call batch".into());
                }
            }
            self.history.push(msg.clone());
            for c in calls {
                let f = &c["function"];
                let result = if f["name"] == "todo_list" {
                    f["arguments"]
                        .as_str()
                        .and_then(|s| serde_json::from_str::<Value>(s).ok())
                        .ok_or("invalid arguments")
                        .and_then(|args| self.todos.call(&args))
                } else {
                    Err("tool not available")
                }
                .unwrap_or_else(|e| json!({"error":e}));
                self.history.push(
                    json!({"role":"tool","tool_call_id":c["id"],"content":result.to_string()}),
                );
            }
        }
        Err("step budget exhausted".into())
    }
}
