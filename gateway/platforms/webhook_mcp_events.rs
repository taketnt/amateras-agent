//! Verified MCP webhook control envelopes. Event delivery is a separate, explicitly authorized step.
use crate::tools::mcp::events::EventRegistry;
use serde_json::{json, Value};
pub const MAX_CHALLENGE_CHARS: usize = 512;
pub const MAX_NOTICE_DETAIL_CHARS: usize = 200;
pub const MAX_EVENT_DATA_CHARS: usize = 32_000;
pub fn mcp_event_delivery_id(route: &Value, payload: &Value) -> Option<String> {
    route["mcp_event"].as_object()?;
    let id = payload["eventId"].as_str().filter(|v| !v.is_empty())?;
    Some(format!("mcp-event:{id}"))
}
pub fn render_mcp_event_prompt(
    route: &Value,
    payload: &Value,
    event_type: &str,
    route_name: &str,
    reader: &str,
    limit: Option<usize>,
) -> Option<String> {
    route["mcp_event"].as_object()?;
    payload.as_object()?;
    let template = route["prompt"].as_str().filter(|s| s.contains("{data}"))?;
    let mut data = serde_json::to_string_pretty(&payload["data"]).ok()?;
    let len = data.chars().count();
    if reader != "agent" && len > MAX_EVENT_DATA_CHARS {
        data = data.chars().take(MAX_EVENT_DATA_CHARS).collect();
        data.push_str(&format!(
            "\n[truncated: the first 32,000 of {len} characters]"
        ));
    }
    let mut out = String::new();
    let mut rest = template;
    while let Some((before, tail)) = rest.split_once('{') {
        out.push_str(before);
        if let Some((key, after)) = tail.split_once('}') {
            match key {
                "data" => out.push_str(&data),
                "event" | "event_type" => out.push_str(event_type),
                "route" | "route_name" => out.push_str(route_name),
                other => {
                    out.push('{');
                    out.push_str(other);
                    out.push('}');
                }
            }
            rest = after;
        } else {
            out.push('{');
            rest = tail;
            break;
        }
    }
    out.push_str(rest);
    if let Some(n) = limit {
        out = out.chars().take(n).collect();
    }
    Some(out)
}
pub enum Decision {
    Reply(u16, Value),
    Retire {
        route: String,
        notice: Option<String>,
        delivery_id: String,
    },
    Event {
        delivery_id: Option<String>,
    },
}
/// Verification must cover the original bytes, route and replay window. Retire is a local
/// instruction to the owner and must be committed before acknowledging termination.
pub fn handle_mcp_event_control(
    registry: &mut EventRegistry,
    route_name: &str,
    body: &[u8],
    verify: impl FnOnce(&str, &[u8]) -> bool,
) -> Decision {
    if !verify(route_name, body) {
        return Decision::Reply(403, json!({"error":"Unauthorized"}));
    }
    let Some(route) = registry
        .route(route_name)
        .filter(|r| r["mcp_event"].is_object())
    else {
        return Decision::Reply(404, json!({"error":"Unknown route"}));
    };
    let payload = match serde_json::from_slice::<Value>(body) {
        Ok(v) if v.is_object() => v,
        _ => return Decision::Reply(400, json!({"error":"Invalid event"})),
    };
    match payload.get("type").and_then(Value::as_str) {
        Some("verification") => {
            let Some(challenge) = payload["challenge"]
                .as_str()
                .filter(|s| !s.is_empty() && s.chars().count() <= MAX_CHALLENGE_CHARS)
            else {
                return Decision::Reply(400, json!({"error":"Invalid verification challenge"}));
            };
            Decision::Reply(200, json!({"challenge":challenge}))
        }
        Some("terminated") => {
            let event = &route["mcp_event"];
            let notice=route["deliver"].as_str().filter(|s|*s!="log").map(|_|{
                let server=event["server"].as_str().unwrap_or("unknown");
                let name=event["name"].as_str().unwrap_or("unknown");
                let detail:String=payload["error"]["message"].as_str().unwrap_or("no reason given")
                    .chars().filter(|c|!c.is_control()).take(MAX_NOTICE_DETAIL_CHARS).collect();
                let code=payload["error"]["code"].as_i64().map(|n|n.to_string()).unwrap_or_else(||"unknown".into());
                format!("MCP server '{server}' ended the subscription to '{name}': {detail} (code {code}). Subscribe again to keep receiving these events.")
            });
            Decision::Retire {
                route: route_name.into(),
                notice,
                delivery_id: format!("mcp-terminated:{route_name}"),
            }
        }
        kind if kind == Some("gap") || payload.get("type").is_none() => {
            let delivery_id = mcp_event_delivery_id(route, &payload);
            if let Some(cursor) = payload["cursor"].as_str().filter(|v| !v.is_empty()) {
                registry.store_cursor(route_name, cursor);
            }
            if kind == Some("gap") {
                Decision::Reply(200, json!({"status":"gap"}))
            } else {
                Decision::Event { delivery_id }
            }
        }
        kind => Decision::Reply(200, json!({"status":"ignored","type":kind})),
    }
}

crate::hermes_cli::config::readers! {
    RouteConfig {
        mcp_event,
        prompt,
        deliver => "log",
    }
}

crate::native::inputs::fields! {
    Event {
        name,
        server,
    }
    Payload {
        challenge,
        cursor,
        data,
        error,
        event_id ["eventId"],
        type_field ["type"],
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Error {
        code,
        message || "no reason given",
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Payload {
        type_field ["type"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    RouteConfig {
        deliver => "log",
        mcp_event,
        prompt,
    }
}
