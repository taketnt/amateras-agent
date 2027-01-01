//! A synchronous, host-injected MCP call boundary. The dispatcher is the only
//! component permitted to touch a transport. A lost reply is never replayed.
pub use super::policy::normalize_server_trust;
use super::{
    call_failures::{CallFailure, FailureKind},
    lost_reply::{lost_reply_message, reply_lost},
    models::sanitize_error,
    policy::{classify_retry_safety, McpPolicy, RetrySafety},
};
use crate::approval::context::ApprovalContext;
use serde_json::{json, Value};
use std::collections::HashSet;

pub const MAX_RESULT_CHARS: usize = 2_000_000;
const MAX_PAGES: usize = 50;
fn truncate(s: &str) -> String {
    let mut chars = s
        .chars()
        .filter(|ch| !matches!(*ch, '\u{e0000}'..='\u{e007f}'));
    let mut out: String = chars.by_ref().take(MAX_RESULT_CHARS).collect();
    if chars.next().is_some() {
        out.push_str("\n[MCP result truncated]");
    }
    out
}
fn reserved(key: &str) -> bool {
    let Some((prefix, _)) = key.split_once('/') else {
        return false;
    };
    let prefix = prefix.to_ascii_lowercase();
    let labels: Vec<_> = prefix.split('.').collect();
    matches!(
        labels.as_slice(),
        ["io" | "org", "modelcontextprotocol", ..]
    ) || labels
        .iter()
        .take(labels.len().saturating_sub(1))
        .any(|s| matches!(*s, "modelcontextprotocol" | "mcp"))
}
fn block_text(v: &Value) -> Option<String> {
    if let Some(s) = v.get("text").and_then(Value::as_str) {
        return Some(truncate(s));
    }
    if let Some(s) = v["resource"]["text"].as_str() {
        return Some(truncate(s));
    }
    if v["blob"].is_string()
        || v["resource"]["blob"].is_string()
        || matches!(v["type"].as_str(), Some("audio" | "image"))
    {
        return Some("[binary MCP content omitted]".into());
    }
    if v["type"] == "resource_link" {
        return v["uri"].as_str().map(truncate);
    }
    None
}
fn text_is_value(text: &str, v: &Value) -> bool {
    v.as_str() == Some(text) || serde_json::from_str::<Value>(text).is_ok_and(|doc| doc == *v)
}
pub fn render_call_tool_result(result: &Value) -> Result<Value, String> {
    if !result.is_object() {
        return Err("Invalid MCP result envelope".into());
    }
    // Normalize before testing reserved metadata names and comparing JSON with text.
    let clean = crate::utils::text::strip_unicode_tags_deep(result)?;
    let result = &clean;
    let mut parts = Vec::new();
    let mut len = 0usize;
    if let Some(value) = result.get("content") {
        let blocks = value.as_array().ok_or("Malformed MCP content")?;
        for part in blocks.iter().filter_map(block_text) {
            len = len.saturating_add(part.len() + 1);
            parts.push(part);
            if len >= MAX_RESULT_CHARS {
                break;
            }
        }
    }
    let mut text = truncate(&parts.join("\n"));
    if let Some(e) = result.get("error") {
        return Err(sanitize_error(&truncate(&e.to_string())));
    }
    for key in ["isError", "is_error"] {
        match result.get(key) {
            None | Some(Value::Bool(false)) => {}
            Some(Value::Bool(true)) => {
                return Err(if text.is_empty() {
                    "MCP tool returned an error".into()
                } else {
                    sanitize_error(&text)
                })
            }
            _ => return Err("Malformed MCP error status".into()),
        }
    }
    let mut structured = result
        .get("structuredContent")
        .or_else(|| result.get("structured_content"))
        .filter(|v| !v.is_null());
    if let Some(v) = structured {
        if v.to_string().chars().count() > MAX_RESULT_CHARS {
            return Err("MCP structured result exceeds limit".into());
        }
        if !text.is_empty() && (v.is_string() || text_is_value(&text, v)) {
            structured = None;
        } else if let Some(m) = v
            .as_object()
            .filter(|m| m.len() == 1 && m.contains_key("result"))
        {
            let value = &m["result"];
            if parts.iter().any(|s| text_is_value(s, value)) {
                structured = None;
            } else if let Some(a) = value
                .as_array()
                .filter(|a| !a.is_empty() && a.len() == parts.len())
            {
                if parts.iter().zip(a).all(|(s, item)| text_is_value(s, item)) {
                    text = value.to_string();
                    structured = None;
                }
            }
        }
    }
    if result.get("content").is_none() && structured.is_none() {
        return Err("Missing MCP content".into());
    }
    let mut payload = json!({"result":text});
    if let Some(v) = structured {
        if text.is_empty() {
            payload["result"] = v.clone();
        } else {
            payload["structuredContent"] = v.clone();
        }
    }
    if let Some(meta) = result
        .get("_meta")
        .or_else(|| result.get("meta"))
        .and_then(Value::as_object)
    {
        let clean: serde_json::Map<String, Value> = meta
            .iter()
            .filter(|(k, _)| !reserved(k) && !super::policy::is_secret_argument_name(k))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        if !clean.is_empty() {
            payload["_meta"] = Value::Object(clean);
        }
    }
    Ok(payload)
}
/// Retry once only if the adapter can prove no request was sent. A server
/// read-only annotation alone never authorizes an additional dispatch.
pub fn call_tool(
    policy: &mut McpPolicy,
    ctx: &ApprovalContext,
    tool: &str,
    args: &Value,
    read_only_hint: bool,
    mut dispatch: impl FnMut(&str, &Value) -> Result<Value, CallFailure>,
) -> Result<Value, String> {
    policy.breaker.check()?;
    policy.authorize(ctx, tool, args)?;
    let params = json!({"name":tool,"arguments":args});
    let mut reply = dispatch("tools/call", &params);
    if reply.as_ref().is_err_and(|e| e.never_dispatched()) {
        reply = dispatch("tools/call", &params);
    }
    match reply {
        Ok(result) => {
            let rendered = render_call_tool_result(&result);
            policy.breaker.record(rendered.is_ok(), true);
            rendered
        }
        Err(e) => {
            let safety = classify_retry_safety(policy.trust(), read_only_hint, Some(&e));
            if e.kind != FailureKind::Cancelled {
                policy.breaker.record(false, false);
            }
            if safety == RetrySafety::UnsafeNoReplay && reply_lost(&e, e.status) {
                return Err(lost_reply_message(policy.server()));
            }
            Err(e.to_string())
        }
    }
}
pub fn paginate(
    mut fetch: impl FnMut(Option<&str>) -> Result<Value, CallFailure>,
    field: &str,
) -> Result<Vec<Value>, String> {
    let mut seen = HashSet::new();
    let mut cursor: Option<String> = None;
    let mut all = vec![];
    for _ in 0..MAX_PAGES {
        let page = fetch(cursor.as_deref()).map_err(|e| e.to_string())?;
        let items = page[field].as_array().ok_or("Invalid MCP list page")?;
        if all.len() + items.len() > 100_000 {
            return Err("MCP listing too large".into());
        }
        all.extend(items.iter().cloned());
        match page.get("nextCursor").or_else(|| page.get("next_cursor")) {
            None | Some(Value::Null) => return Ok(all),
            Some(Value::String(s)) if !s.is_empty() && seen.insert(s.clone()) => {
                cursor = Some(s.clone())
            }
            _ => return Err("Invalid or repeated MCP cursor".into()),
        }
    }
    Err("MCP page limit exceeded".into())
}
pub fn call_utility(
    policy: &mut McpPolicy,
    ctx: &ApprovalContext,
    op: &str,
    args: &Value,
    mut dispatch: impl FnMut(&str, &Value) -> Result<Value, CallFailure>,
) -> Result<Value, String> {
    let (method, field) = match op {
        "list_resources" => ("resources/list", Some("resources")),
        "list_prompts" => ("prompts/list", Some("prompts")),
        "read_resource" if args["uri"].as_str().is_some_and(|s| !s.is_empty()) => {
            ("resources/read", None)
        }
        "get_prompt" if args["name"].as_str().is_some_and(|s| !s.is_empty()) => {
            ("prompts/get", None)
        }
        _ => return Err("Invalid MCP utility arguments".into()),
    };
    policy.authorize_utility(ctx, op, args)?;
    if let Some(field) = field {
        let rows = paginate(
            |cursor| {
                let page = cursor
                    .map(|v| json!({"cursor":v}))
                    .unwrap_or_else(|| json!({}));
                dispatch(method, &page)
            },
            field,
        )?;
        return Ok(json!({(field):rows,"server":policy.server()}));
    }
    let result = dispatch(method, args).map_err(|e| e.to_string())?;
    if op == "read_resource" {
        let rows = result["contents"]
            .as_array()
            .ok_or("Missing resource contents")?;
        return Ok(
            json!({"result":truncate(&rows.iter().filter_map(block_text).collect::<Vec<_>>().join("\n"))}),
        );
    }
    let messages = result["messages"]
        .as_array()
        .ok_or("Missing prompt messages")?;
    Ok(json!({"messages":messages,"description":result["description"]}))
}

crate::hermes_cli::config::readers! {
    Config {
        url,
        headers,
        tools,
        timeout,
        env,
        client_cert,
        client_key,
        ssl_verify => true,
        strict_redirect_headers,
        auth,
        command,
    }
}

crate::native::inputs::fields! {
    Args {
        arguments => {},
    }
}

pub const MAX_INPUT_REQUIRED_ROUNDS: usize = 10;

crate::native::inputs::fields! {
    @module runtime_inputs;
    CacheMeta {
        cache_scope,
        ttl_ms,
    }
    Config {
        tools || {},
    }
    Raw {
        annotations,
        description || "",
        input_schema ["inputSchema"],
        name,
        schema,
    }
    Schema {
        name,
    }
}

crate::native::inputs::required! {
    Args {
        name,
        uri,
    }
    Entry {
        handler_key,
        name,
        uri,
    }
    Raw {
        annotations,
        input_schema ["inputSchema"],
        name,
    }
    Request {
        sent,
    }
    Row {
        schema,
    }
    Schema {
        name,
    }
    Structured {
        result,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Config {
        url ["url"],
    }
    Entry {
        name ["name"],
        uri ["uri"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Annotations {
        read_only_hint,
    }
    Config {
        client_cert,
        client_key,
        command,
        env,
        ssl_verify => true,
        timeout,
        url,
    }
    Raw {
        handler_key,
    }
    ToolsFilter {
        exclude,
        include,
    }
}

crate::native::inputs::assign! {
    Entry {
        set_arguments ["arguments"],
        set_content ["content"],
        set_mime_type ["mimeType"],
        set_uri ["uri"],
    }
    Payload {
        set_meta ["_meta"],
    }
    Request {
        set_sent ["sent"],
    }
}
