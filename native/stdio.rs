use serde_json::Value;
use std::io::{self, BufRead, Read, Write};
pub trait Provider {
    fn answer_only(&mut self, history: &[Value]) -> Result<Value, String> {
        self.complete(history)
    }
    /// Return an assistant message (not a full completion envelope).
    fn complete(&mut self, history: &[Value]) -> Result<Value, String>;
}

pub struct Stdio;
impl Provider for Stdio {
    fn complete(&mut self, history: &[Value]) -> Result<Value, String> {
        exchange(history, &[crate::tools::todo_tool::schema()])
    }
    fn answer_only(&mut self, history: &[Value]) -> Result<Value, String> {
        exchange(history, &[])
    }
}
fn exchange(history: &[Value], tools: &[Value]) -> Result<Value, String> {
    let request = crate::agent::turn_api_request::build_api_request(history, tools, &Value::Null)?;
    crate::agent::turn_api_call::perform_api_call(&request, send)
}
fn send(request: &Value) -> Result<Value, String> {
    let mut out = io::stdout().lock();
    writeln!(out, "{request}")
        .and_then(|_| out.flush())
        .map_err(|e| e.to_string())?;
    drop(out);
    let mut line = String::new();
    let n = io::stdin()
        .lock()
        .take(1048577)
        .read_line(&mut line)
        .map_err(|e| e.to_string())?;
    if n == 0 || n > 1048576 {
        return Err("missing or oversized response".into());
    }
    serde_json::from_str(&line).map_err(|e| e.to_string())
}
