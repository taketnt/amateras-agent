//! One-shot JSONL output. Pass only approved display-safe event data;
//! diagnostics stay on stderr and no provider is started by this module.
use super::turn_exit::{turn_exit_code, CredentialFlags};
use crate::cron::jobs_time::now_epoch;
use serde_json::{json, Value};
use std::{collections::HashMap, io::Write};

pub const TOOL_OUTPUT_CAP: usize = 5000;

pub fn stream_json_requested(args: &mut Value) -> Result<bool, (i32, &'static str)> {
    if args["output_format"] != "stream-json" {
        return Ok(false);
    }
    if !["query", "query_file"]
        .iter()
        .any(|k| args[*k].as_str().is_some_and(|s| !s.is_empty()))
    {
        return Err((2, "Error: --format stream-json requires -q/--query."));
    }
    if args["tui"] == true {
        return Err((2, "Error: --format stream-json cannot be used with --tui."));
    }
    args["quiet"] = Value::Bool(true);
    Ok(true)
}

fn text(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(s) => s.to_owned(),
        _ => value.to_string(),
    }
}

pub struct StreamJsonEmitter<W, E> {
    output: W,
    diagnostics: E,
    session_id: String,
    start: f64,
    clock: fn() -> f64,
    tools: HashMap<String, f64>,
    terminal: Option<i32>,
    closed: bool,
}

impl<W: Write, E: Write> StreamJsonEmitter<W, E> {
    pub fn new(output: W, diagnostics: E, model: &str, session: &str) -> Self {
        Self::with_clock(output, diagnostics, model, session, now_epoch)
    }

    pub fn with_clock(
        output: W,
        diagnostics: E,
        model: &str,
        session: &str,
        clock: fn() -> f64,
    ) -> Self {
        let mut emitter = Self {
            output,
            diagnostics,
            session_id: session.into(),
            start: clock(),
            clock,
            tools: HashMap::new(),
            terminal: None,
            closed: false,
        };
        emitter.emit(json!({
            "type":"system", "subtype":"init", "model":model, "session_id":session
        }));
        emitter
    }

    fn emit(&mut self, mut payload: Value) {
        if self.closed || self.terminal.is_some() {
            return;
        }
        payload["timestamp"] = json!(((self.clock)() * 1000.0) as i64);
        if writeln!(self.output, "{payload}")
            .and_then(|_| self.output.flush())
            .is_err()
        {
            self.closed = true;
        }
    }

    pub fn bind_session(&mut self, session: &str) {
        if !session.is_empty() && self.terminal.is_none() {
            self.session_id = session.into();
        }
    }

    pub fn on_text_delta(&mut self, delta: Option<&str>) {
        if let Some(s) = delta.filter(|s| !s.is_empty()) {
            self.emit(json!({"type":"text","text":s}));
        }
    }

    pub fn on_tool_progress(&mut self, event_type: &str, event: &Value) {
        if self.closed || self.terminal.is_some() {
            return;
        }
        let name = event["tool_name"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or("unknown");
        let id = event["tool_call_id"].as_str().filter(|s| !s.is_empty());
        let key = id.unwrap_or(name);
        let mut payload = json!({"name":name});
        if let Some(id) = id {
            payload["tool_call_id"] = json!(id);
        }
        match event_type {
            "tool.started" => {
                self.tools.insert(key.to_string(), (self.clock)());
                payload["type"] = json!("tool_use");
                if event["args"].is_object()
                    && !crate::tools::mcp::transport::sensitive_arguments(&event["args"])
                {
                    payload["input"] = event["args"].clone();
                }
            }
            "tool.completed" => {
                let now = (self.clock)();
                let elapsed = now - self.tools.remove(key).unwrap_or(now);
                let seconds = event["duration"]
                    .as_f64()
                    .filter(|v| *v > 0.0)
                    .unwrap_or(elapsed);
                let mut output = text(&event["result"]);
                if let Some((index, _)) = output.char_indices().nth(TOOL_OUTPUT_CAP) {
                    output.truncate(index);
                    output.push_str("...");
                }
                payload["type"] = json!("tool_result");
                payload["output"] = json!(output);
                payload["duration_ms"] = json!((seconds * 1000.0) as u64);
                payload["is_error"] = json!(event["is_error"] == true);
            }
            _ => return,
        }
        self.emit(payload);
    }

    pub fn emit_turn_result(
        &mut self,
        result: &Value,
        session: &str,
        kanban_worker: bool,
        flags: CredentialFlags,
    ) -> i32 {
        let code = turn_exit_code(result, kanban_worker, flags);
        self.emit_result(result, session, code)
    }

    pub fn emit_result(&mut self, result: &Value, session: &str, exit_code: i32) -> i32 {
        if let Some(code) = self.terminal {
            return code;
        }
        self.bind_session(session);
        let code = if exit_code == 0 && result["failed"] == true {
            1
        } else {
            exit_code
        };
        let answer = if result.is_object() {
            text(&result["final_response"])
        } else {
            text(result)
        };
        let count = |key: &str| result[key].as_u64().unwrap_or_default();
        let mut payload = json!({
            "type":"result","session_id":self.session_id,"exit_code":code,"text":answer,
            "tokens":{
                "input":count("input_tokens"),"output":count("output_tokens"),
                "total":count("total_tokens"),"cache_read":count("cache_read_tokens"),
                "cache_write":count("cache_write_tokens")
            },
            "duration_ms":(((self.clock)()-self.start)*1000.0) as u64
        });
        if !result["error"].is_null() && result["error"] != false && result["error"] != "" {
            payload["error"] = json!(text(&result["error"]));
        }
        if result["replay_gap"] == true {
            payload["replay_gap"] = json!(true);
        }
        self.emit(payload);
        self.terminal = Some(code);
        let _ = writeln!(self.diagnostics, "\nsession_id: {}", self.session_id);
        let _ = self.diagnostics.flush();
        code
    }

    pub fn into_writers(self) -> (W, E) {
        (self.output, self.diagnostics)
    }
}

crate::native::inputs::fields! {
    Kwargs {
        duration,
        is_error => false,
        result || "",
        tool_call_id,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        error,
        failed,
        final_response || "",
        replay_gap,
    }
}

crate::native::inputs::required! {
    Data {
        error,
    }
    Kwargs {
        tool_call_id,
    }
}

crate::native::inputs::assign! {
    Payload {
        set_error ["error"],
        set_input ["input"],
        set_replay_gap ["replay_gap"] => true,
        set_tool_call_id ["tool_call_id"],
    }
}

crate::native::inputs::checks! {
    Data {
        has_error ["error"] truthy,
        has_replay_gap ["replay_gap"] truthy,
    }
    Kwargs {
        has_tool_call_id ["tool_call_id"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn invalid_modes_have_usage_status() {
        let mut args = json!({"output_format":"stream-json"});
        assert_eq!(stream_json_requested(&mut args).unwrap_err().0, 2);
        args["query_file"] = json!("-");
        args["tui"] = json!(true);
        assert_eq!(stream_json_requested(&mut args).unwrap_err().0, 2);
        args["tui"] = json!(false);
        assert_eq!(stream_json_requested(&mut args), Ok(true));
        assert_eq!(args["quiet"], true);
    }

    #[test]
    fn parallel_ids_whitespace_and_single_terminal_result() {
        fn tick() -> f64 {
            static CLOCK: AtomicUsize = AtomicUsize::new(0);
            CLOCK.fetch_add(1, Ordering::Relaxed) as f64
        }
        let mut sink = StreamJsonEmitter::with_clock(Vec::new(), Vec::new(), "model", "", tick);
        sink.bind_session("accepted");
        sink.on_text_delta(Some("\n "));
        sink.on_text_delta(None);
        sink.on_tool_progress("reasoning", &Value::Null);
        for id in ["a", "b"] {
            sink.on_tool_progress("tool.started", &json!({"tool_name":"t","tool_call_id":id}));
        }
        sink.on_tool_progress(
            "tool.completed",
            &json!({"tool_name":"t","tool_call_id":"a","result":"字".repeat(5001)}),
        );
        let result = json!({"interrupted":true,"replay_gap":true,"input_tokens":2});
        assert_eq!(
            sink.emit_turn_result(&result, "", false, CredentialFlags::default()),
            130
        );
        assert_eq!(sink.emit_result(&Value::Null, "wrong", 0), 130);
        sink.on_text_delta(Some("late"));
        let (out, err) = sink.into_writers();
        let rows: Vec<Value> = String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(rows.len(), 6);
        assert_eq!(rows[0]["subtype"], "init");
        assert_eq!(rows[1]["text"], "\n ");
        assert_eq!(rows[4]["duration_ms"], 4000);
        assert_eq!(rows[4]["output"].as_str().unwrap().chars().count(), 5003);
        assert_eq!(rows[5]["tokens"]["input"], 2);
        assert_eq!(rows[5]["replay_gap"], true);
        assert_eq!(String::from_utf8(err).unwrap(), "\nsession_id: accepted\n");
    }
}
