//! Bounded, detached event views for explicitly registered plugins.
use serde_json::{json, Value};
use std::{collections::BTreeSet, net::IpAddr};
pub type Json = Value;
pub type Arguments = serde_json::Map<String, Value>;
pub const MAX_DEPTH: usize = 64;
pub const MAX_VALUES: usize = 1_000_000;
type Result<T> = std::result::Result<T, &'static str>;

fn check(v: &Value, depth: usize, budget: &mut usize) -> Result<()> {
    if depth > MAX_DEPTH || *budget == 0 {
        return Err("event limit exceeded");
    }
    *budget -= 1;
    match v {
        Value::Object(m) => {
            for item in m.values() {
                check(item, depth + 1, budget)?;
            }
        }
        Value::Array(a) => {
            for item in a {
                check(item, depth + 1, budget)?;
            }
        }
        _ => {}
    }
    Ok(())
}
pub fn thaw(v: &Value) -> Result<Value> {
    let mut budget = MAX_VALUES;
    check(v, 0, &mut budget)?;
    Ok(v.clone())
}

fn parts(url: &str) -> Option<(String, String, Option<u16>, &str)> {
    if url
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || c == '\\')
    {
        return None;
    }
    let (scheme, rest) = url.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    if !matches!(scheme.as_str(), "http" | "https") {
        return None;
    }
    let rest = rest.split(['?', '#']).next()?;
    let (authority, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    if authority.contains('@') {
        return None;
    }
    let (host, port) = if let Some(v) = authority.strip_prefix('[') {
        let (ip, tail) = v.split_once(']')?;
        ip.parse::<std::net::Ipv6Addr>().ok()?;
        (
            ip,
            if tail.is_empty() {
                None
            } else {
                Some(tail.strip_prefix(':')?.parse().ok()?)
            },
        )
    } else if let Some((host, p)) = authority.split_once(':') {
        (host, Some(p.parse().ok()?))
    } else {
        (authority, None)
    };
    if host.is_empty() || port == Some(0) {
        return None;
    }
    Some((scheme, host.to_ascii_lowercase(), port, path))
}
pub fn route_locality(url: &str) -> Option<&'static str> {
    let (_, host, _, _) = parts(url)?;
    let name = host.strip_suffix('.').unwrap_or(&host);
    if name.is_empty() {
        return None;
    }
    if name == "localhost" {
        return Some("loopback");
    }
    if name.ends_with(".local") || name.ends_with(".lan") || name == "host.openshell.internal" {
        return Some("private");
    }
    let Ok(addr) = name.parse::<IpAddr>() else {
        return Some("remote");
    };
    let addr = match addr {
        IpAddr::V6(v) => v.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(addr),
        _ => addr,
    };
    if addr.is_unspecified() {
        return None;
    }
    if addr.is_loopback() {
        return Some("loopback");
    }
    let private = match addr {
        IpAddr::V4(ip) => {
            ip.is_private() || ip.is_link_local() || matches!(ip.octets(), [100, 64..=127, _, _])
        }
        IpAddr::V6(ip) => ip.is_unique_local() || ip.is_unicast_link_local(),
    };
    Some(if private { "private" } else { "remote" })
}
pub fn local_model_url(url: &str) -> Option<String> {
    let (scheme, host, port, path) = parts(url)?;
    let host = match host.as_str() {
        "::1" => "[::1]",
        "127.0.0.1" | "localhost" | "host.openshell.internal" => host.as_str(),
        _ => return None,
    };
    let suffix = port.map(|p| format!(":{p}")).unwrap_or_default();
    Some(format!("{scheme}://{host}{suffix}{path}"))
}

#[derive(Clone, Debug)]
pub struct Event {
    kind: &'static str,
    values: Arguments,
    empty_ids: BTreeSet<String>,
}
impl Event {
    pub fn kind(&self) -> &'static str {
        self.kind
    }
    pub fn values(&self) -> &Arguments {
        &self.values
    }
    pub fn present(&self, field: &str) -> bool {
        self.values.contains_key(field)
    }
    pub fn empty_ids(&self) -> &BTreeSet<String> {
        &self.empty_ids
    }
}
fn select(v: &Value, keys: &str) -> Value {
    Value::Object(
        keys.split_whitespace()
            .filter_map(|k| Some((k.into(), v.get(k)?.clone())))
            .collect(),
    )
}
fn source(v: &Value) -> Result<Value> {
    let out = select(
        v,
        "platform chat_id thread_id user_id message_id source_kind chat_type",
    );
    if out == json!({}) {
        return Err("missing source");
    }
    Ok(out)
}
fn inbound(v: &Value) -> Result<Value> {
    let event = &v["event"];
    let mut out = select(event, "text message_id");
    out["source_view"] = source(&event["source"])?;
    out["ingress_variant"] = v
        .get("ingress_variant")
        .cloned()
        .unwrap_or(json!("unknown"));
    for (from, to) in [
        ("message_type", "kind"),
        ("media_types", "media_descriptors"),
        ("reply_to_message_id", "reply_ref"),
    ] {
        if let Some(field) = event.get(from) {
            out[to] = field.clone();
        }
    }
    Ok(out)
}
fn assistant(v: &Value) -> Result<Value> {
    let mut out = select(v, "role content name id");
    if out == json!({}) {
        return Err("invalid assistant");
    }
    if let Some(calls) = v.get("tool_calls") {
        if calls.is_null() {
            out["tool_calls"] = Value::Null;
            return Ok(out);
        }
        let mut rows = vec![];
        for c in calls.as_array().ok_or("invalid calls")? {
            let mut row = select(c, "id type name arguments");
            if let Some(f) = c.get("function") {
                row["function"] = select(f, "name arguments");
            }
            if row == json!({}) {
                return Err("invalid tool call");
            }
            rows.push(row);
        }
        out["tool_calls"] = Value::Array(rows);
    }
    Ok(out)
}
fn tick(v: &Value) -> Result<Value> {
    let mut out=select(v,"reclaimed promoted reconciled_orphans reaped_terminal_workers skipped_unassigned auto_assigned_default skipped_nonspawnable skipped_per_profile_capped crashed auto_blocked timed_out stale respawn_guarded rate_limited skipped_locked memory_pressure");
    if out.get("skipped_locked").is_none() {
        return Err("missing dispatch state");
    }
    if let Some(spawned) = v.get("spawned") {
        let mut rows = Vec::new();
        for row in spawned.as_array().ok_or("invalid dispatch rows")? {
            let a = row
                .as_array()
                .filter(|r| r.len() == 3)
                .ok_or("invalid dispatch row")?;
            rows.push(json!([a[0], a[1]]));
        }
        out["spawned"] = Value::Array(rows);
    }
    Ok(out)
}
fn field(kind: &str, key: &str, v: &Value) -> Result<Value> {
    Ok(match (kind, key) {
        (_, "base_url") => json!(v.as_str().and_then(local_model_url)),
        (_, "assistant_message") => assistant(v)?,
        ("DispatchTick", "result") => tick(v)?,
        ("Admitted", "source_view") => source(v)?,
        (_, "middleware_trace") if !v.is_null() => {
            let a = v
                .as_array()
                .filter(|a| a.iter().all(Value::is_object))
                .ok_or("invalid trace")?;
            Value::Array(
                a.iter()
                    .map(|row| select(row, "source reason name"))
                    .collect(),
            )
        }
        ("SessionClosing" | "SessionReset", "reason") => match v.as_str() {
            None | Some("") => Value::Null,
            Some("new_session" | "session_boundary") => json!("new_session"),
            Some("idle_timeout" | "lru_evict") => json!("expired"),
            Some(s)
                if matches!(s, "shutdown" | "tui_shutdown") || s.starts_with("compute_host_") =>
            {
                json!("shutdown")
            }
            _ => json!("closed"),
        },
        _ => v.clone(),
    })
}
fn alias(key: &str) -> &str {
    match key {
        "message" => "error_message",
        "body_preview" => "error_body",
        "request_preview" => "request",
        "response_preview" => "response",
        "source_view" => "source",
        "redacted_params" => "params",
        "payload_view" => "payload",
        _ => key,
    }
}
pub type Field = (&'static str, bool, &'static str);
fn valid(t: &str, v: &Value) -> bool {
    match t {
        "any" => true,
        "map" => v.is_object(),
        "bool" => v.is_boolean(),
        "int" => v.is_i64() || v.is_u64(),
        "id" => v.is_string() || valid("int", v),
        "str" => v.is_string(),
        "ingress" => matches!(v.as_str(), Some("messaging" | "producer" | "unknown")),
        "strings" => v.as_array().is_some_and(|a| a.iter().all(Value::is_string)),
        "questions" => v.as_array().is_some_and(|a| {
            a.iter().all(|q| {
                q.as_object().is_some_and(|m| m.len() == 4)
                    && q["id"].is_string()
                    && q["question"].is_string()
                    && valid("strings", &q["choices"])
                    && q["multi_select"].is_boolean()
            })
        }),
        _ => false,
    }
}
pub fn project(kind: &'static str, data: &Value, schema: &[Field]) -> Result<Event> {
    let mut budget = MAX_VALUES;
    check(data, 0, &mut budget)?;
    let view;
    let data = if kind == "Inbound" {
        view = inbound(data)?;
        &view
    } else {
        data
    };
    let mut out = Event {
        kind,
        values: Arguments::new(),
        empty_ids: BTreeSet::new(),
    };
    for &(k, required, t) in schema {
        let key = if kind == "Inbound" { k } else { alias(k) };
        let Some(raw) = data.get(key) else {
            if required {
                return Err("missing event field");
            }
            continue;
        };
        let mut v = field(kind, k, raw)?;
        if (k.ends_with("_id") || k == "session_key") && v == "" {
            if required {
                return Err("missing event id");
            }
            out.empty_ids.insert(k.into());
            v = Value::Null;
        }
        if (required || !v.is_null()) && !valid(t, &v) {
            return Err("invalid event field");
        }
        out.values.insert(k.into(), v);
    }
    if kind == "TurnEnded" && out.values.is_empty() {
        return Err("missing turn facts");
    }
    Ok(out)
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        event,
        ingress_variant => "unknown",
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Result {
        skipped_locked ["skipped_locked"],
    }
}

crate::native::inputs::assign! {
    Message {
        set_tool_calls ["tool_calls"],
    }
    Result {
        set_function ["function"],
        set_spawned ["spawned"],
    }
    View {
        set_ingress_variant ["ingress_variant"],
        set_source_view ["source_view"],
    }
}
