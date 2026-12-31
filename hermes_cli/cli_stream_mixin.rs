//! Incremental reply framing. The terminal host handles styling and line width.
use super::cli_stream_output::StreamOutput;
use crate::agent::think_scrubber::StreamingThinkScrubber;
use serde_json::Value;
use std::{collections::HashMap, thread::ThreadId};

pub fn pop_call_entry<T>(
    by_name: &mut HashMap<String, Vec<(String, T)>>,
    name: &str,
    call_id: &str,
) -> Option<T> {
    let entries = by_name.get_mut(name)?;
    let i = entries
        .iter()
        .position(|(id, _)| call_id.is_empty() || id == call_id)
        .or_else(|| entries.iter().position(|(id, _)| id.is_empty()))?;
    let (_, value) = entries.remove(i);
    if entries.is_empty() {
        by_name.remove(name);
    }
    Some(value)
}

pub fn slow_command_status(command: &str) -> &'static str {
    let cmd = command.trim().to_ascii_lowercase();
    match cmd.as_str() {
        "/reload mcp" => return "cli.stream.busy_reload_mcp",
        "/reload skills" => return "cli.stream.busy_reload_skills",
        _ => {}
    }
    for (prefix, key) in [
        ("/skills search", "cli.stream.busy_skills_search"),
        ("/skills browse", "cli.stream.busy_skills_browse"),
        ("/skills inspect", "cli.stream.busy_skills_inspect"),
        ("/skills install", "cli.stream.busy_skills_install"),
        ("/skills", "cli.stream.busy_skills"),
        ("/browser", "cli.stream.busy_browser"),
    ] {
        if cmd.starts_with(prefix) {
            return key;
        }
    }
    "cli.stream.processing_command"
}

#[derive(Default)]
pub struct CliStream {
    pub gate: StreamOutput,
    scrubber: StreamingThinkScrubber,
    visible: String,
    held: Vec<String>,
    calls: HashMap<String, Vec<(String, Value)>>,
    open: bool,
}

impl CliStream {
    pub fn on_tool_start(&mut self, id: &str, name: &str, args: Value) {
        self.calls
            .entry(name.to_string())
            .or_default()
            .push((id.to_string(), args));
    }

    pub fn on_tool_complete(&mut self, id: &str, name: &str) -> Option<Value> {
        pop_call_entry(&mut self.calls, name, id)
    }

    pub fn streamed_text_this_turn(&self) -> &str {
        &self.visible
    }

    pub fn status(&mut self, line: String, paint: impl FnOnce(&str)) {
        let gate = self.gate.clone();
        gate.worker_output(|| {
            if self.open {
                self.held.push(line);
            } else {
                paint(&line);
            }
        });
    }

    pub fn stream_delta(&mut self, delta: Option<&str>, mut paint: impl FnMut(&str)) {
        let gate = self.gate.clone();
        gate.worker_output(|| {
            if let Some(text) = delta {
                if !text.is_empty() {
                    self.open = true;
                    let output = self.scrubber.feed(text);
                    if !output.is_empty() {
                        self.visible.push_str(&output);
                        paint(&output);
                    }
                }
            } else {
                self.finish(&mut paint);
            }
        });
    }

    fn finish(&mut self, mut paint: impl FnMut(&str)) {
        let tail = self.scrubber.flush();
        if !tail.is_empty() {
            self.visible.push_str(&tail);
            paint(&tail);
        }
        self.open = false;
        self.scrubber.reset();
        for line in self.held.drain(..) {
            paint(&line);
        }
    }

    pub fn seal_worker(&mut self, id: ThreadId, mut paint: impl FnMut(&str) + Send + 'static) {
        let mut buffered = Vec::new();
        self.finish(|text| buffered.push(text.to_owned()));
        self.gate.seal_worker(id, move || {
            for text in buffered {
                paint(&text);
            }
        });
    }

    pub fn reset_stream_state(&mut self) {
        self.scrubber.reset();
        self.visible.clear();
        self.held.clear();
        self.calls.clear();
        self.open = false;
    }
}

crate::native::inputs::fields! {
    Kwargs {
        duration => 0.0,
        moa_count,
        moa_index,
        percent,
        result,
        sep => " ",
        tool_call_id,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parallel_calls_keep_identity() {
        let mut stream = CliStream::default();
        stream.on_tool_start("first", "search", Value::from(1));
        stream.on_tool_start("second", "search", Value::from(2));
        assert_eq!(stream.on_tool_complete("absent", "search"), None);
        assert_eq!(
            stream.on_tool_complete("second", "search"),
            Some(Value::from(2))
        );
        assert_eq!(
            stream.on_tool_complete("first", "search"),
            Some(Value::from(1))
        );
    }

    #[test]
    fn split_tags_and_held_status() {
        let mut stream = CliStream::default();
        let mut output = String::new();
        stream.stream_delta(Some("<thi"), |s| output.push_str(s));
        stream.status("!".into(), |s| output.push_str(s));
        stream.stream_delta(Some("nk>secret</think>visible"), |s| output.push_str(s));
        stream.stream_delta(None, |s| output.push_str(s));
        assert_eq!(output, "visible!");
        assert_eq!(stream.streamed_text_this_turn(), "visible");
    }
}
