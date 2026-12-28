// Text-only transport, based on hermes-official-plugins v0.5.12.
// Authentication and the network connection stay inside the installed CLI.
use crate::Provider;
use serde_json::{json, Value};
use std::{
    io::{Read, Write},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

pub const ID: &str = "claude-subscription-directsdk-experimental";
pub struct DirectSdk;
const LIMIT: u64 = 8 * 1024 * 1024;

fn invoke(args: &[&str], input: Option<Vec<u8>>, timeout: Duration) -> Result<Vec<u8>, String> {
    let mut child = Command::new("claude")
        .args(args)
        .env("DISABLE_AUTOUPDATER", "1")
        .env("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1")
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "cannot start claude; install the official CLI and sign in")?;
    let start = Instant::now();
    let mut reader = child.stdout.take().unwrap().take(LIMIT + 1);
    let (tx, rx) = mpsc::channel();
    let writer = child.stdin.take();
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let read = reader.read_to_end(&mut bytes);
        let _ = tx.send((read, bytes));
    });
    let written = thread::spawn(move || match (writer, input) {
        (Some(mut w), Some(data)) => w.write_all(&data),
        _ => Ok(()),
    });
    let result = (|| {
        let (read, bytes) = rx.recv_timeout(timeout).map_err(|_| "claude timed out")?;
        read.map_err(|_| "cannot read claude output")?;
        if bytes.len() as u64 > LIMIT {
            return Err("claude output too large");
        }
        loop {
            if start.elapsed() >= timeout {
                return Err("claude timed out");
            }
            if let Some(status) = child.try_wait().map_err(|_| "cannot wait for claude")? {
                if !status.success() {
                    return Err("claude failed; check local login and plan limits");
                }
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        if !matches!(written.join(), Ok(Ok(()))) {
            return Err("cannot write claude input");
        }
        Ok(bytes)
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result.map_err(String::from)
}

fn answer(bytes: &[u8]) -> Result<Value, String> {
    let mut result = None;
    for line in bytes
        .split(|b| *b == b'\n')
        .filter(|line| !line.iter().all(u8::is_ascii_whitespace))
    {
        let event: Value = serde_json::from_slice(line).map_err(|_| "invalid claude event")?;
        match event["type"].as_str() {
            Some("result")
                if result.is_none()
                    && event["subtype"] == "success"
                    && event["is_error"] == false =>
            {
                let text = event["result"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .ok_or("empty claude result")?;
                result = Some(json!({"role":"assistant","content":text}));
            }
            Some("result" | "error" | "tool_use" | "control_request") | None => {
                return Err("claude request failed or requires tools".into())
            }
            Some("assistant")
                if event["message"]["content"]
                    .as_array()
                    .is_some_and(|blocks| blocks.iter().any(|b| b["type"] == "tool_use")) =>
            {
                return Err("tool use is disabled".into())
            }
            _ => {}
        }
    }
    result.ok_or_else(|| "missing claude result".into())
}

impl Provider for DirectSdk {
    fn complete(&mut self, history: &[Value]) -> Result<Value, String> {
        let [msg] = history else {
            return Err("only a single user message is supported".into());
        };
        let text = msg["content"]
            .as_str()
            .filter(|t| {
                msg["role"] == "user" && !t.trim().is_empty() && !t.trim_start().starts_with('/')
            })
            .ok_or("expected plain user text")?;
        let status = invoke(&["auth", "status"], None, Duration::from_secs(15))?;
        let auth: Value =
            serde_json::from_slice(&status).map_err(|_| "invalid claude auth status")?;
        if auth["loggedIn"] != true || auth["authMethod"] != "claude.ai" {
            return Err("expected a personal Claude Code login; no fallback".into());
        }
        let frame = json!({"type":"user","message":{"role":"user","content":text},"parent_tool_use_id":null,"session_id":""});
        let data = invoke(
            &[
                "-p",
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
                "--verbose",
                "--tools",
                "",
                "--strict-mcp-config",
                "--mcp-config",
                r#"{"mcpServers":{}}"#,
                "--setting-sources",
                "",
                "--disable-slash-commands",
                "--permission-mode",
                "dontAsk",
                "--max-turns",
                "1",
                "--no-session-persistence",
            ],
            Some(format!("{frame}\n").into_bytes()),
            Duration::from_secs(180),
        )?;
        answer(&data)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_incomplete_or_ambiguous_results() {
        let ok = r#"{"type":"result","subtype":"success","is_error":false,"result":"ok"}"#;
        assert_eq!(answer(ok.as_bytes()).unwrap()["content"], "ok");
        for bad in ["",r#"{"type":"assistant"}"#,r#"{"type":"result","is_error":true}"#,"invalid",&format!("{ok}\n{ok}"),&format!("{{\"type\":\"assistant\",\"message\":{{\"content\":[{{\"type\":\"tool_use\"}}]}}}}\n{ok}")]{
            assert!(answer(bad.as_bytes()).is_err())
        }
    }
}
