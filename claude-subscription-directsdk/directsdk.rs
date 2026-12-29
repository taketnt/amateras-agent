// Text history transport, based on hermes-official-plugins v0.5.12.
// Authentication and the network connection stay inside the installed CLI.
use crate::Provider;
use serde_json::{json, Value};
use std::{
    io::{BufRead, BufReader, Read, Write},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

pub const ID: &str = "claude-subscription-directsdk-experimental";
pub struct DirectSdk;
const LIMIT: u64 = 8 * 1024 * 1024;

fn text_blocks(content: &Value) -> Result<Vec<Value>, String> {
    let mut blocks = Vec::new();
    let mut add = |text: &str| -> Result<(), String> {
        if text.trim().is_empty() {
            return Err("empty message content".into());
        }
        blocks.push(json!({"type":"text","text":text}));
        Ok(())
    };
    if let Some(text) = content.as_str() {
        add(text)?;
    } else if let Some(parts) = content.as_array() {
        for part in parts {
            if part["type"] != "text" {
                return Err("expected text-only content".into());
            }
            add(part["text"].as_str().ok_or("invalid text block")?)?;
        }
    }
    if blocks.is_empty() {
        return Err("expected a text message".into());
    }
    Ok(blocks)
}

fn prepare_history(history: &[Value]) -> Result<Vec<Value>, String> {
    let mut frames: Vec<Value> = Vec::new();
    for row in history {
        if !row["data_use"].is_null() && !row["data_use"].as_array().is_some_and(Vec::is_empty)
            || !row["display_metadata"]["data_use"].is_null()
                && !row["display_metadata"]["data_use"]
                    .as_array()
                    .is_some_and(Vec::is_empty)
        {
            return Err("restricted history cannot be sent to Claude".into());
        }
        if !row["function_call"].is_null()
            || !row["tool_calls"].is_null()
                && !row["tool_calls"].as_array().is_some_and(Vec::is_empty)
        {
            return Err("tool history is unsupported".into());
        }
        let role = match row["role"].as_str() {
            Some("user") => "user",
            Some("assistant") if !frames.is_empty() => "assistant",
            _ => return Err("expected a user-led text history".into()),
        };
        let blocks = text_blocks(&row["content"])?;
        if role == "user"
            && blocks.iter().any(|b| {
                b["text"]
                    .as_str()
                    .is_some_and(|s| s.trim_start().starts_with('/'))
            })
        {
            return Err("slash commands are disabled".into());
        }
        if let Some(last) = frames
            .last_mut()
            .filter(|r| role == "user" && r["type"] == "user")
        {
            last["message"]["content"]
                .as_array_mut()
                .ok_or("invalid history")?
                .extend(blocks);
            continue;
        }
        let mut frame = json!({"type":role,"message":{"role":role,"content":blocks}});
        if role == "user" {
            frame["text_not_typed"] = json!(true);
            frame["shouldQuery"] = json!(false);
        }
        frames.push(frame);
    }
    let last = frames
        .last_mut()
        .filter(|m| m["type"] == "user")
        .ok_or("history must end with a user request")?;
    last.as_object_mut()
        .ok_or("invalid history frame")?
        .remove("shouldQuery");
    Ok(frames)
}

fn exchange(
    child: std::process::ChildStdout,
    mut stdin: Option<std::process::ChildStdin>,
    frames: Vec<Value>,
) -> Result<Vec<u8>, String> {
    let mut reader = BufReader::new(child.take(LIMIT + 1));
    let mut sent = 0usize;
    for frame in frames {
        let writer = stdin.as_mut().ok_or("missing claude input")?;
        let mut bytes = serde_json::to_vec(&frame).map_err(|_| "invalid history frame")?;
        bytes.push(b'\n');
        sent = sent.saturating_add(bytes.len());
        if sent > LIMIT as usize {
            return Err("claude history too large".into());
        }
        writer
            .write_all(&bytes)
            .and_then(|_| writer.flush())
            .map_err(|_| "cannot write claude input")?;
        if frame["shouldQuery"] == false {
            loop {
                let mut line = Vec::new();
                if reader
                    .read_until(b'\n', &mut line)
                    .map_err(|_| "claude replay read failed")?
                    == 0
                {
                    return Err("missing claude replay acknowledgement".into());
                }
                let ack: Value = serde_json::from_slice(&line)
                    .map_err(|_| "invalid claude replay acknowledgement")?;
                match ack["type"].as_str() {
                    Some("system" | "rate_limit_event") => continue,
                    Some("result")
                        if ack["num_turns"] == 0
                            && ack["is_error"] == false
                            && ack["subtype"] == "success" =>
                    {
                        break
                    }
                    _ => return Err("claude did not confirm zero-turn history replay".into()),
                }
            }
        }
    }
    drop(stdin);
    let mut bytes = Vec::new();
    reader
        .read_to_end(&mut bytes)
        .map_err(|_| "cannot read claude output")?;
    if reader.get_ref().limit() == 0 {
        return Err("claude output too large".into());
    }
    Ok(bytes)
}

fn invoke(args: &[&str], input: Option<Vec<Value>>, timeout: Duration) -> Result<Vec<u8>, String> {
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
    let stdout = child.stdout.take().ok_or("missing claude output")?;
    let stdin = child.stdin.take();
    let (tx, rx) = mpsc::sync_channel(1);
    thread::spawn(move || {
        let _ = tx.send(exchange(stdout, stdin, input.unwrap_or_default()));
    });
    let result: Result<Vec<u8>, String> = (|| {
        let bytes = rx.recv_timeout(timeout).map_err(|_| "claude timed out")??;
        loop {
            if start.elapsed() >= timeout {
                return Err("claude timed out".into());
            }
            if let Some(status) = child.try_wait().map_err(|_| "cannot wait for claude")? {
                if !status.success() {
                    return Err("claude failed; check local login and plan limits".into());
                }
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        Ok(bytes)
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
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
        let frames = prepare_history(history)?;
        let status = invoke(&["auth", "status"], None, Duration::from_secs(15))?;
        let auth: Value =
            serde_json::from_slice(&status).map_err(|_| "invalid claude auth status")?;
        if auth["loggedIn"] != true || auth["authMethod"] != "claude.ai" {
            return Err("expected a personal Claude Code login; no fallback".into());
        }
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
            Some(frames),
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
