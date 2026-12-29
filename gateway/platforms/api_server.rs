//! Loopback HTTP adapter. One authenticated local operator per process.
use super::api_server_runs::{Failure, Runs};
use serde_json::{json, Value};
use std::{
    io::{Cursor, Read},
    sync::{Arc, Mutex},
};
use tiny_http::{Method, Request, Response, Server};

type Reply = Response<Cursor<Vec<u8>>>;
fn json_reply(code: u16, data: Value) -> Reply {
    Response::from_string(data.to_string())
        .with_status_code(code)
        .with_header(
            "Content-Type: application/json"
                .parse::<tiny_http::Header>()
                .unwrap(),
        )
}
fn header<'a>(req: &'a Request, name: &'static str) -> Result<Option<&'a str>, Failure> {
    let mut h = req.headers().iter().filter(|h| h.field.equiv(name));
    let value = h.next().map(|h| h.value.as_str());
    if h.next().is_some() {
        return Err((400, "duplicate_header"));
    }
    Ok(value)
}
fn authenticated(req: &Request, secret: &str) -> bool {
    let Ok(Some(value)) = header(req, "Authorization") else {
        return false;
    };
    let Some((scheme, token)) = value.split_once(' ') else {
        return false;
    };
    if !scheme.eq_ignore_ascii_case("Bearer") || token.len() != secret.len() {
        return false;
    }
    token
        .bytes()
        .zip(secret.bytes())
        .fold(0u8, |acc, (a, b)| acc | std::hint::black_box(a ^ b))
        == 0
}
fn read_json(req: &mut Request) -> Result<Value, Failure> {
    let mut bytes = Vec::new();
    req.as_reader()
        .take(65537)
        .read_to_end(&mut bytes)
        .map_err(|_| (400, "invalid_body"))?;
    if bytes.len() > 65536 {
        return Err((413, "input_too_large"));
    }
    serde_json::from_slice(&bytes).map_err(|_| (400, "invalid_json"))
}
fn route(req: &mut Request, secret: &str, runs: &Mutex<Runs>) -> Result<Reply, Failure> {
    if !authenticated(req, secret) {
        return Err((401, "invalid_api_key"));
    }
    let actor = crate::gateway::approval_actor::Actor::local_operator();
    if req.method() == &Method::Post && req.url() == "/v1/runs" {
        let key = header(req, "Idempotency-Key")?.map(str::to_owned);
        let body = read_json(req)?;
        let (value, replayed) = runs.lock().unwrap().admit(body, key, &actor)?;
        let mut reply = json_reply(202, value);
        if replayed {
            reply.add_header(
                "Idempotency-Replayed: true"
                    .parse::<tiny_http::Header>()
                    .unwrap(),
            );
        }
        return Ok(reply);
    }
    if req.method() == &Method::Post {
        let id = req
            .url()
            .strip_prefix("/v1/runs/")
            .and_then(|s| s.strip_suffix("/approval"))
            .filter(|id| !id.is_empty() && !id.contains('/'))
            .ok_or((404, "not_found"))?;
        let run = runs.lock().unwrap().find(id)?;
        return Ok(json_reply(200, run.respond(&read_json(req)?, &actor)?));
    }
    if req.method() != &Method::Get {
        return Err((404, "not_found"));
    }
    let (path, query) = req.url().split_once('?').unwrap_or((req.url(), ""));
    let rest = path.strip_prefix("/v1/runs/").ok_or((404, "not_found"))?;
    let (id, events) = rest
        .strip_suffix("/events")
        .map_or((rest, false), |id| (id, true));
    let run = runs.lock().unwrap().find(id)?;
    if !events {
        return Ok(json_reply(200, run.snapshot()));
    }
    let cursor = header(req, "Last-Event-ID")?
        .or_else(|| query.split('&').find_map(|p| p.strip_prefix("last_seq=")))
        .and_then(|s| s.trim().parse::<i64>().ok())
        .unwrap_or(-1);
    let frame = if let Some(event) = run.next_event(cursor) {
        format!("id: {}\ndata: {event}\n\n", event["seq"])
    } else if cursor >= 0 {
        String::new()
    } else {
        ": pending\n\n".into()
    };
    Ok(Response::from_string(frame).with_header(
        "Content-Type: text/event-stream"
            .parse::<tiny_http::Header>()
            .unwrap(),
    ))
}

pub fn serve(port: u16) -> Result<(), String> {
    let key = std::env::var("AMATERAS_API_SERVER_KEY")
        .ok()
        .filter(|k| !k.is_empty() && k.bytes().all(|b| b.is_ascii_graphic()))
        .ok_or("set AMATERAS_API_SERVER_KEY to a nonempty visible ASCII token")?;
    let server = Arc::new(Server::http(("127.0.0.1", port)).map_err(|e| e.to_string())?);
    let runs = Mutex::new(Runs::open(&key)?);
    eprintln!("Listening on http://{}", server.server_addr());

    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                for mut request in server.incoming_requests() {
                    let mut reply =
                        route(&mut request, &key, &runs).unwrap_or_else(|(status, code)| {
                            let error = json!({
                                "message": code, "type": "invalid_request_error",
                                "param": null, "code": code
                            });
                            json_reply(status, json!({"error":error}))
                        });
                    reply.add_header(
                        "Cache-Control: no-store"
                            .parse::<tiny_http::Header>()
                            .unwrap(),
                    );
                    let _ = request.respond(reply);
                }
            });
        }
    });
    Ok(())
}
