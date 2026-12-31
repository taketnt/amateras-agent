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
    LocalEndpoint::default().connect(program)
}

/// Keep the original loopback URL and profile while allowing a new owner
/// instance and authority epoch after a restart. Never retain a ticket.
#[derive(Default)]
pub struct LocalEndpoint {
    destination: Option<(String, String)>,
}

impl LocalEndpoint {
    fn check(&mut self, v: &Value) -> Result<(), Failure> {
        let url = v["url"].as_str().ok_or(Failure::NotSent)?;
        let profile = v["endpoint"]["profile_id"]
            .as_str()
            .filter(|p| !p.is_empty())
            .ok_or(Failure::NotSent)?;
        let next = (url.to_owned(), profile.to_owned());
        if self.destination.as_ref().is_some_and(|old| *old != next) {
            return Err(Failure::Refusal {
                reason: "owner_mismatch".into(),
                code: None,
                data: Value::Null,
            });
        }
        self.destination = Some(next);
        Ok(())
    }

    pub fn connect(&mut self, program: &std::ffi::OsStr) -> Result<Socket, Failure> {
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
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(10))
                }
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
        self.check(&v)?;
        Socket::open(v["url"].as_str().ok_or(Failure::NotSent)?, Some(&sub))
            .map(|s| s.bind(&v["endpoint"]))
    }
}
#[test]
fn reconnect_pins_url_and_profile_but_permits_owner_restart() {
    let mut pin = LocalEndpoint::default();
    let mut v = json!({"url":"ws://127.0.0.1:9999/api/ws","endpoint":{"profile_id":"a","instance_id":"owner"}});
    assert!(pin.check(&v).is_ok());
    v["endpoint"]["instance_id"] = json!("replacement");
    assert!(pin.check(&v).is_ok());
    v["endpoint"]["profile_id"] = json!("b");
    assert!(pin.check(&v).is_err());
    v["endpoint"]["profile_id"] = json!("a");
    v["url"] = json!("ws://127.0.0.1:9998/api/ws");
    assert!(pin.check(&v).is_err());
}
