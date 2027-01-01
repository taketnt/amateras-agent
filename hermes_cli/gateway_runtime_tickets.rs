//! Bounded JSON-lines protocol for a local, authorized requesting process.
//! The caller supplies a private output stream. No tickets go to diagnostics.
use super::gateway_lock_repair::Decision;
use super::gateway_runtime_attach::{
    failure_message, mint_ticket, Endpoint, GatewayDiscovery, Host, Ticket, TicketUnavailable,
    DISCOVER_TIMEOUT,
};
use crate::gateway::runtime_bootstrap::TTL_SECONDS;
use serde_json::{json, Value};
use std::io::{self, BufRead, Read, Write};
use std::path::{Path, PathBuf};

pub const TICKETS_PROTOCOL: u64 = 1;
pub const TICKET_PURPOSES: [&str; 4] = [
    "native-http",
    "native-profile-create",
    "native-profile-registry",
    "interactive",
];
pub const MAX_REQUEST_LINE_BYTES: usize = 64 * 1024;
pub const PROFILE_NOT_SERVED: &str = "profile_not_served";

pub trait TicketHost: Host {
    fn windows_service_session(&self) -> bool;
    /// Only existing, resolved and authorized homes under this installation.
    fn profile_home(&self, name: &str) -> Option<PathBuf>;
    fn identify(&self, control_home: &Path, timeout: f64) -> Option<Value>;
}

fn write(out: &mut dyn Write, v: &Value) -> io::Result<()> {
    serde_json::to_writer(&mut *out, v).map_err(io::Error::from)?;
    out.write_all(b"\n")?;
    out.flush()
}

enum Line {
    End,
    Overlong,
    Body(Vec<u8>),
}

fn request_line(stream: &mut dyn BufRead) -> io::Result<Line> {
    let limit = MAX_REQUEST_LINE_BYTES + 2;
    let mut buf = Vec::new();
    let mut over = false;
    loop {
        buf.clear();
        let n = (&mut *stream)
            .take(limit as u64)
            .read_until(b'\n', &mut buf)?;
        if n == 0 && !over {
            return Ok(Line::End);
        }
        if n == limit && buf.last() != Some(&b'\n') {
            over = true;
            continue;
        }
        for c in [b'\n', b'\r'] {
            if buf.last() == Some(&c) {
                buf.pop();
            }
        }
        return Ok(if over || buf.len() > MAX_REQUEST_LINE_BYTES {
            Line::Overlong
        } else {
            Line::Body(buf)
        });
    }
}

fn valid_profile(name: &str) -> bool {
    let valid = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit();
    name.len() <= 64
        && name.bytes().next().is_some_and(valid)
        && name.bytes().all(|c| valid(c) || matches!(c, b'-' | b'_'))
        && !matches!(name, "amateras" | "test" | "tmp" | "root" | "sudo")
}

fn gateway_lacks(endpoint: &Endpoint, path: &Path, payload: &Value) -> bool {
    let Some(entries) = payload["served_profiles"].as_array() else {
        return false;
    };
    if payload["instance_id"] != endpoint.instance_id || payload["state"] != "ready" {
        return false;
    }
    let mut seen = false;
    for entry in entries {
        let Some(id) = entry["profile_id"].as_str().filter(|id| !id.is_empty()) else {
            return false;
        };
        if Path::new(id) == path {
            return false;
        }
        seen |= id == endpoint.profile_id;
    }
    seen
}

fn mint(
    host: &impl TicketHost,
    home: &Path,
    endpoint: &Endpoint,
    purpose: &str,
    profile: Option<&Path>,
) -> Result<Ticket, TicketUnavailable> {
    if purpose == "interactive" {
        return mint_ticket(host, home, endpoint, purpose, "host");
    }
    let Some(path) = profile.filter(|p| *p != Path::new(&endpoint.profile_id)) else {
        return mint_ticket(host, home, endpoint, purpose, "profile");
    };
    let mut routed = endpoint.clone();
    let control = endpoint
        .control_home
        .as_deref()
        .unwrap_or_else(|| Path::new(&endpoint.profile_id));
    routed.control_home = Some(control.to_owned());
    routed.profile_id = path
        .to_str()
        .ok_or_else(|| TicketUnavailable::new("invalid_profile", None))?
        .to_owned();
    mint_ticket(host, home, &routed, purpose, "profile").map_err(|e| {
        if host
            .identify(control, DISCOVER_TIMEOUT)
            .is_some_and(|v| gateway_lacks(endpoint, path, &v))
        {
            TicketUnavailable::new(PROFILE_NOT_SERVED, None)
        } else {
            e
        }
    })
}

fn refuse(id: &Value, code: &str, message: &str) -> Value {
    json!({"id":id,"ok":false,"error":{"code":code,"message":message}})
}

fn reply(
    line: Line,
    profile: impl FnOnce(&str) -> Option<PathBuf>,
    issue: impl FnOnce(&str, Option<&Path>) -> Result<Ticket, TicketUnavailable>,
) -> Value {
    let invalid = |msg: &str| refuse(&Value::Null, "invalid_request", msg);
    let Line::Body(bytes) = line else {
        return invalid(&format!(
            "request line is longer than {MAX_REQUEST_LINE_BYTES} bytes"
        ));
    };
    let Ok(req) = serde_json::from_slice::<Value>(&bytes) else {
        return invalid("request line is not JSON");
    };
    if !req.is_object() {
        return invalid("request must be a JSON object");
    }
    let id = &req["id"];
    if !(id.is_string() || id.is_i64() || id.is_u64()) {
        return invalid("id must be an integer or a string");
    }
    let purpose = req["purpose"].as_str().unwrap_or_default();
    if !TICKET_PURPOSES.contains(&purpose) {
        let msg = format!("purpose must be one of: {}", TICKET_PURPOSES.join(", "));
        return refuse(id, "unsupported_purpose", &msg);
    }
    let home = if let Some(value) = req.get("profile") {
        if purpose == "interactive" {
            return refuse(
                id,
                "invalid_request",
                "an interactive ticket takes no profile: it serves every one",
            );
        }
        let name = value.as_str().unwrap_or_default().trim();
        if !valid_profile(name) {
            return refuse(id, "invalid_request", "profile must be a profile name");
        }
        let Some(path) = profile(name).filter(|p| p.is_absolute()) else {
            return refuse(id, "unknown_profile", "no such profile on this host");
        };
        Some(path)
    } else {
        None
    };
    match issue(purpose, home.as_deref()) {
        Ok(ticket) => {
            json!({"id":id,"ok":true,"ticket":ticket.into_secret(),"expires_in":TTL_SECONDS})
        }
        Err(e) if e.reason == PROFILE_NOT_SERVED => refuse(
            id,
            PROFILE_NOT_SERVED,
            "the running gateway does not serve this profile",
        ),
        Err(e) => {
            let detail = e
                .detail
                .filter(|d| !d.is_empty())
                .map(|d| format!(" ({d})"))
                .unwrap_or_default();
            let msg = format!("gateway refused the ticket: {}{detail}", e.reason);
            refuse(id, "ticket_unavailable", &msg)
        }
    }
}

fn exit_code(r: &GatewayDiscovery) -> i32 {
    match r.reason_code.as_str() {
        "deadline" => 5,
        "authorization" | "profile_mismatch" | "gateway_elevated" | "gateway_other_session" => 4,
        _ => match r.state.as_str() {
            "incompatible" => 3,
            "draining" => 6,
            "starting" | "absent" => 5,
            _ => 7,
        },
    }
}

pub fn cmd_gateway_tickets(
    host: &impl TicketHost,
    home: &Path,
    probe: bool,
    input: &mut dyn BufRead,
    out: &mut dyn Write,
) -> io::Result<i32> {
    if probe {
        write(
            out,
            &json!({
                "protocol":TICKETS_PROTOCOL,"purposes":TICKET_PURPOSES,
                "windows_service_session":host.windows_service_session(),
            }),
        )?;
        return Ok(0);
    }
    Decision::default()
        .lock_decision(
            || host.may_repair(home),
            |decision| {
                let profile = host.resolve(home, decision).map_err(|_| {
                    io::Error::new(io::ErrorKind::PermissionDenied, "profile unavailable")
                })?;
                let receipt = host.discover(&profile, DISCOVER_TIMEOUT, decision);
                let Some(endpoint) = receipt.endpoint.as_ref().filter(|_| receipt.attachable())
                else {
                    write(
                        out,
                        &json!({"type":"error","error":{
                            "code":receipt.state,"reason_code":receipt.reason_code,
                            "message":failure_message(&receipt),
                        }}),
                    )?;
                    return Ok(exit_code(&receipt));
                };
                write(
                    out,
                    &json!({
                        "type":"hello","protocol":TICKETS_PROTOCOL,"endpoint":endpoint.payload(),
                    }),
                )?;
                loop {
                    let line = request_line(input)?;
                    if matches!(line, Line::End) {
                        return Ok(0);
                    }
                    let result = reply(
                        line,
                        |name| host.profile_home(name),
                        |purpose, requested| mint(host, &profile, endpoint, purpose, requested),
                    );
                    write(out, &result)?;
                }
            },
        )
        .or_else(|e: io::Error| {
            if e.kind() == io::ErrorKind::BrokenPipe {
                Ok(0)
            } else {
                Err(e)
            }
        })
}

crate::native::inputs::fields! {
    Payload {
        instance_id,
        served_profiles,
        state,
    }
    Request {
        id,
        purpose,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        profile_id,
    }
}

crate::native::inputs::required! {
    Request {
        profile,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Request {
        profile ["profile"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oversized_lines_do_not_desynchronize_stream() {
        let mut bytes = vec![b'a'; MAX_REQUEST_LINE_BYTES + 1];
        bytes.extend_from_slice(b"\n{}\r\n");
        let mut stream = &bytes[..];
        assert!(matches!(request_line(&mut stream).unwrap(), Line::Overlong));
        assert!(matches!(request_line(&mut stream).unwrap(), Line::Body(b) if b == b"{}"));
        assert!(matches!(request_line(&mut stream).unwrap(), Line::End));
    }

    #[test]
    fn invalid_requests_never_reach_issuer() {
        for req in [
            json!({"id":false,"purpose":"native-http"}),
            json!({"id":2,"purpose":"interactive","profile":null}),
            json!({"id":"r","purpose":"native-http","profile":"../root"}),
            json!({"id":1,"purpose":"worker-adoption"}),
        ] {
            let line = Line::Body(serde_json::to_vec(&req).unwrap());
            let v = reply(line, |_| panic!(), |_, _| panic!());
            assert_eq!(v["ok"], false);
        }
    }
}
