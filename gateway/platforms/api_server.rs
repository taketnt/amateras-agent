//! Loopback HTTP adapter. One authenticated local operator per process.
use super::api_server_runs::{Failure, Runs};
use serde_json::{json, Value};
use std::{
    io::Cursor,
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
    let bytes = crate::gateway::run_api::read_bounded_http_body(req.as_reader(), None, 65536)
        .map_err(|error| match error.kind() {
            std::io::ErrorKind::InvalidData => (413, "input_too_large"),
            _ => (400, "invalid_body"),
        })?;
    serde_json::from_slice(&bytes).map_err(|_| (400, "invalid_json"))
}
fn completion(req: &mut Request, runs: &Mutex<Runs>, chat: bool) -> Result<Reply, Failure> {
    use super::api_server_openai_routes::{parse_chat_messages, parse_responses_input};
    let key = header(req, "Idempotency-Key")?.map(str::to_owned);
    let body = read_json(req)?;
    let invalid = (400, "unsupported_request");
    let input = if chat { "messages" } else { "input" };
    for (k, v) in body.as_object().ok_or(invalid)? {
        match k.as_str() {
            "model" if v == "amateras" => (),
            "stream" | "store" if v == false => (),
            field if field == input => (),
            _ => return Err(invalid),
        }
    }
    let raw = &body[input];
    let text = if !chat && raw.is_string() {
        raw.as_str().unwrap().to_owned()
    } else {
        let [turn] = raw.as_array().ok_or(invalid)?.as_slice() else {
            return Err(invalid);
        };
        if turn["role"] != "user"
            || turn.as_object().is_none_or(|obj| {
                obj.keys()
                    .any(|k| !matches!(k.as_str(), "role" | "content" | "type"))
            })
            || turn.get("type").is_some_and(|v| v != "message")
            || !turn["content"].is_string()
        {
            return Err(invalid);
        }
        let messages = if chat {
            parse_chat_messages(std::slice::from_ref(turn), false)
                .map_err(|_| invalid)?
                .1
        } else {
            parse_responses_input(raw, false).map_err(|_| invalid)?
        };
        messages
            .first()
            .and_then(|m| m["content"].as_str())
            .ok_or(invalid)?
            .to_owned()
    };
    if text.trim().is_empty() {
        return Err(invalid);
    }
    // Leave workers available to answer approval requests, even on replay.
    static WAITER: Mutex<()> = Mutex::new(());
    let _slot = WAITER.try_lock().map_err(|_| (429, "run_busy"))?;
    let actor = crate::gateway::approval_actor::Actor::local_operator();
    let (run, replayed) = {
        let mut runs = runs.lock().unwrap();
        let (receipt, replayed) = runs.admit(json!({"input":text}), key, &actor)?;
        (
            runs.find(receipt["run_id"].as_str().ok_or((500, "invalid_receipt"))?)?,
            replayed,
        )
    };
    let state = run.wait_for_result();
    let id = state["run_id"].as_str().ok_or((500, "invalid_run"))?;
    let created = state["created_at"].as_f64().unwrap_or_default() as u64;
    let output = &state["output"];
    let mut reply = match state["status"].as_str() {
        Some("completed") if chat => json_reply(
            200,
            json!({
                "id":format!("chatcmpl-{id}"),"object":"chat.completion","model":"amateras","created":created,
                "choices":[{"index":0,"message":{"role":"assistant","content":output},"finish_reason":"stop"}]
            }),
        ),
        Some("completed") => json_reply(
            200,
            json!({
                "id":format!("resp_{id}"),"object":"response","model":"amateras","created_at":created,
                "status":"completed","store":false,"error":null,
                "output":[{"id":format!("msg_{id}"),"type":"message","role":"assistant","status":"completed",
                "content":[{"type":"output_text","text":output,"annotations":[]}]}]
            }),
        ),
        Some("waiting_for_approval" | "running") => json_reply(
            202,
            json!({"run_id":id,"status":state["status"],"poll":format!("/v1/runs/{id}")}),
        ),
        _ => json_reply(
            422,
            json!({"run_id":id,"error":{"type":"run_error","code":state["status"],"message":"Run did not complete"}}),
        ),
    };
    if replayed {
        reply.add_header(
            "Idempotency-Replayed: true"
                .parse::<tiny_http::Header>()
                .unwrap(),
        );
    }
    Ok(reply)
}
fn route(req: &mut Request, secret: &str, runs: &Mutex<Runs>) -> Result<Reply, Failure> {
    if !authenticated(req, secret) {
        return Err((401, "invalid_api_key"));
    }
    if req.method() == &Method::Post {
        match req.url() {
            "/v1/chat/completions" => return completion(req, runs, true),
            "/v1/responses" => return completion(req, runs, false),
            _ => (),
        }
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
    let handle = crate::gateway::run_api::start_gateway_api(
        std::net::SocketAddr::from(([127, 0, 0, 1], port)),
        false,
    )
    .map_err(|err| match err {
        crate::gateway::run_api::BindFailure::Primary(e)
        | crate::gateway::run_api::BindFailure::Companion(e) => e.to_string(),
    })?;
    handle
        .socket
        .set_nonblocking(false)
        .map_err(|e| e.to_string())?;
    let server = Arc::new(Server::from_listener(handle.socket, None).map_err(|e| e.to_string())?);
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

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("API_SERVER_CORS_ORIGINS", InputType::Text, None),
        Input::new("API_SERVER_HOST", InputType::Text, None),
        Input::new("API_SERVER_PORT", InputType::Integer, None),
    ]
};

crate::hermes_cli::config::readers! {
    ModelConfig {
        browser_model_lock,
    }
    RouteCfg {
        model,
        provider,
    }
}

pub fn matches_true_request_bool_strings(value: &str) -> bool {
    matches!(value, "1" | "true" | "yes" | "on")
}

pub fn lookup_media_mime(key: &str) -> Option<&'static str> {
    match key {
        ".png" => Some("image/png"),
        ".jpg" | ".jpeg" => Some("image/jpeg"),
        ".gif" => Some("image/gif"),
        ".webp" => Some("image/webp"),
        ".bmp" => Some("image/bmp"),
        _ => None,
    }
}

pub fn lookup_security_headers(key: &str) -> Option<&'static str> {
    match key {
        "Content-Security-Policy" => Some("default-src 'none'; frame-ancestors 'none'"),
        "Permissions-Policy" => Some("camera=(), microphone=(), geolocation=()"),
        "Strict-Transport-Security" => Some("max-age=31536000; includeSubDomains"),
        "X-Content-Type-Options" => Some("nosniff"),
        "X-Frame-Options" => Some("DENY"),
        "X-XSS-Protection" => Some("0"),
        "Referrer-Policy" => Some("no-referrer"),
        _ => None,
    }
}

pub fn matches_text_part_types(value: &str) -> bool {
    matches!(value, "text" | "input_text" | "output_text")
}

pub const ORDERED_RUNTIME_AGENT_OVERRIDE_KEYS: &[&str] = &[
    "api_key",
    "base_url",
    "provider",
    "api_mode",
    "command",
    "args",
    "credential_pool",
    "capabilities",
    "request_overrides",
];

pub fn matches_false_request_bool_strings(value: &str) -> bool {
    matches!(value, "0" | "false" | "no" | "off")
}

pub fn matches_file_part_types(value: &str) -> bool {
    matches!(value, "file" | "input_file")
}

pub fn matches_image_part_types(value: &str) -> bool {
    matches!(value, "image_url" | "input_image")
}

pub const ORDERED_USAGE_TOKEN_KEYS: &[&str] = &["input_tokens", "output_tokens", "total_tokens"];
