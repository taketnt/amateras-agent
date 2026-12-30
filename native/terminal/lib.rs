#![forbid(unsafe_code)]
#[path = "../../tui_gateway/contracts/__init__.rs"]
pub mod contracts;
#[path = "../../hermes_cli/gateway_client.rs"]
pub mod gateway_client;
#[path = "../../hermes_cli/gateway_connection.rs"]
pub mod gateway_connection;
#[path = "../../hermes_cli/gateway_side.rs"]
pub mod gateway_side;

use gateway_client::{Failure, Socket};
use serde_json::{json, Value};
use std::{
    io::Read,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

/// Invoke only an explicitly selected local CLI. Never start or replace an owner.
pub fn attach(program: &std::ffi::OsStr) -> Result<Socket, Failure> {
    let mut child = Command::new(program)
        .args(["gateway", "attach", "--json"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|_| Failure::NotSent)?;
    let stdout = child.stdout.take().unwrap();
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let parse = || {
            let mut buf = Vec::new();
            stdout
                .take(65537)
                .read_to_end(&mut buf)
                .map_err(|_| Failure::NotSent)?;
            if buf.len() > 65536 {
                return Err(Failure::NotSent);
            }
            serde_json::from_slice::<Value>(&buf).map_err(|_| Failure::NotSent)
        };
        let _ = tx.send(parse());
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match child.try_wait() {
            Ok(Some(s)) if s.success() => break,
            Ok(Some(_)) => return Err(Failure::NotSent),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Failure::NotSent);
            }
        }
    }
    let v = rx
        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .map_err(|_| Failure::NotSent)??;
    let ticket = v["ticket"]
        .as_str()
        .filter(|t| {
            !t.is_empty()
                && t.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        })
        .ok_or(Failure::NotSent)?;
    let protocol = contracts::base::PROTOCOL;
    let sub = format!("hermes-gateway-ticket.{ticket}");
    if v["protocol"] != protocol || v["protocols"] != json!([protocol, sub]) {
        return Err(Failure::NotSent);
    }
    Socket::open(v["url"].as_str().ok_or(Failure::NotSent)?, Some(&sub))
        .map(|s| s.bind(&v["endpoint"]))
}
