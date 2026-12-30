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
    read_response(&mut io::stdin().lock())
}
fn read_response(input: &mut impl BufRead) -> Result<Value, String> {
    use crate::agent::chat_completion_helpers::{parse_provider_sse_events, ChatStream};
    // One byte of lookahead distinguishes an oversized response from a clean EOF.
    let mut reader = input.take(1_048_577);
    let mut frame = String::new();
    let mut stream = ChatStream::default();
    let mut first = true;
    let mut failure: Option<String> = None;
    loop {
        let offset = frame.len();
        let n = reader.read_line(&mut frame).map_err(|e| e.to_string())?;
        if reader.limit() == 0 || (first && n == 0) {
            return Err("missing or oversized response".into());
        }
        if first {
            first = false;
            if ![":", "event:", "data:", "id:", "retry:"]
                .iter()
                .any(|prefix| frame.starts_with(prefix))
            {
                return serde_json::from_str(&frame).map_err(|e| e.to_string());
            }
        }
        if n > 0 && !matches!(&frame[offset..], "\n" | "\r\n") {
            continue;
        }
        let mut done = false;
        for event in parse_provider_sse_events(&frame) {
            if done {
                return Err("unexpected frame after stream terminator".into());
            }
            if event["event"]
                .as_str()
                .is_some_and(|s| s.eq_ignore_ascii_case("error"))
                || event["status_code"].as_u64().is_some_and(|v| v >= 400)
            {
                failure.get_or_insert_with(|| "provider returned a stream error".into());
            }
            let data = event["data"].as_str().unwrap_or_default().trim();
            if data.is_empty() {
                continue;
            }
            if data == "[DONE]" {
                done = true;
                continue;
            }
            // Drain a failed reply to its own terminator so the next turn
            // cannot mistake its remaining chunks for a fresh answer.
            if failure.is_none() {
                match serde_json::from_str::<Value>(data) {
                    Ok(chunk) => {
                        stream.feed(&chunk);
                        failure = stream.failure().map(stream_error);
                    }
                    Err(_) => failure = Some("invalid provider stream data".into()),
                }
            }
        }
        if done || n == 0 {
            break;
        }
        frame.clear();
    }
    if let Some(err) = failure {
        return Err(err);
    }
    let mut response = stream.finish().map_err(|e| stream_error(&e))?;
    let scrub = crate::agent::redaction::exact_stream::ExactValueStreamScrubber::new(&[], &[])?;
    crate::agent::reasoning_summaries::redact_reasoning_fields(
        &mut response["choices"][0]["message"],
        &scrub,
    )?;
    Ok(response)
}

// The input can include credentials or private reasoning. Do not echo raw diagnostics.
fn stream_error(e: &crate::agent::chat_completion_helpers::ProviderStreamError) -> String {
    match e.status_code {
        Some(status) => format!("provider stream error (HTTP {status})"),
        None => "invalid or empty provider stream".into(),
    }
}

#[cfg(test)]
mod chat_wire_tests {
    use super::*;
    use crate::agent::turn_response_check::assistant_choice;
    use serde_json::json;
    fn result(text: &str) -> Result<Value, String> {
        assistant_choice(read_response(&mut text.as_bytes())?)
    }
    #[test]
    fn stream_then_json() {
        let mut input = concat!(
            ": keepalive\r\n\r\n",
            "data: {\"choices\":\r\ndata: [{\"delta\":{\"content\":\"日\"}}]}\r\n\r\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"本\"},\"finish_reason\":\"stop\"}]}\n\n",
            "data: {\"choices\":[],\"usage\":{\"completion_tokens\":2}}\n\ndata: [DONE]\n\n",
            "{\"role\":\"assistant\",\"content\":\"next\"}\n"
        )
        .as_bytes();
        let response = read_response(&mut input).unwrap();
        assert_eq!(response["usage"]["completion_tokens"], 2);
        assert_eq!(assistant_choice(response).unwrap()["content"], "日本");
        assert_eq!(read_response(&mut input).unwrap()["content"], "next");
        assert!(input.is_empty());
    }
    #[test]
    fn errors_are_not_answers() {
        for frame in [
            "event: error\ndata: private diagnostic\n\n",
            "data: {\"error_type\":422,\"error_message\":\"private diagnostic\"}\n\n",
            "data: private diagnostic\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"private diagnostic\"}}]}\n\n",
            "data: [DONE]\n\n",
        ] {
            assert!(!result(frame).unwrap_err().contains("private diagnostic"));
        }
        assert!(result("data: {\"choices\":[{\"delta\":{\"content\":\"Connect timeout, please try again later.\"},\"finish_reason\":\"stop\"}]}\n\n").is_err());
        assert!(result("data: {\"choices\":[{\"delta\":{\"refusal\":\"declined\"},\"finish_reason\":\"stop\"}]}\n\n").unwrap()["finish_reason"]=="content_filter");
    }
    #[test]
    fn entire_response_has_one_budget() {
        let input = format!(
            ": {}\n\n: {}\n\ndata: [DONE]\n\n",
            "a".repeat(524288),
            "b".repeat(524288)
        );
        assert!(result(&input).unwrap_err().contains("oversized"));
    }
    #[test]
    fn failed_stream_stops_at_terminator() {
        let mut text=concat!("data: bad\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"stale\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n",
"{\"role\":\"assistant\",\"content\":\"next\"}\n").as_bytes();
        assert!(read_response(&mut text).is_err());
        assert_eq!(read_response(&mut text).unwrap()["content"], "next");
    }
    #[test]
    fn unsigned_copies_are_masked() {
        let d = json!({"choices":[{"delta":{"content":"answer","reasoning":"field password: example","reasoning_details":[{"type":"reasoning.text","text":"field password: example"},{"type":"reasoning.summary","signature":"proof","summary":"field password: signed"}]},"finish_reason":"stop"}]});
        let m = result(&format!("data: {d}\n\n")).unwrap();
        assert_eq!(m["reasoning_content"], "field password: ***");
        assert_eq!(m["reasoning_details"][0]["text"], "field password: ***");
        assert_eq!(
            m["reasoning_details"][1]["summary"],
            "field password: signed"
        );
    }
    #[test]
    fn split_calls_require_confirmation() {
        let a = json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"t","function":{"name":"todo_list","arguments":"{\"todos\":"}}]}}]});
        let b = json!({"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"[]}"}}]}}]});
        let f = json!({"choices":[{"delta":{},"finish_reason":"tool_calls"}]});
        let chunks = format!("data: {a}\n\ndata: {b}\n\n");
        assert!(result(&chunks).is_err());
        let finished = format!("{chunks}data: {f}\n\n");
        let m = result(&finished).unwrap();
        assert_eq!(
            m["tool_calls"][0]["function"]["arguments"],
            "{\"todos\":[]}"
        );
        assert!(result(&format!("{finished}data: {a}\n\n")).is_err());
        assert!(result(&format!("{chunks}data: invalid\n\ndata: {f}\n\n")).is_err());
    }
}
