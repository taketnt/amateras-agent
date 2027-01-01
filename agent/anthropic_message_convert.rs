//! Offline OpenAI-style history to Anthropic Messages conversion.
use super::anthropic_thinking_policy::{anthropic_thinking_route, route_replays_prior_thinking};
use serde_json::{json, Value};
use std::collections::HashSet;

fn list(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn s(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn kind(v: &Value) -> &str {
    s(&v["type"])
}
fn thinking(v: &Value) -> bool {
    matches!(kind(v), "thinking" | "redacted_thinking")
}
fn text(t: &str) -> Value {
    json!({"type":"text","text":t})
}
fn blank(v: &Value) -> bool {
    kind(v) == "text" && s(&v["text"]).trim().is_empty()
}
fn cache(mut block: Value, src: &Value) -> Value {
    if src["cache_control"].is_object() {
        block["cache_control"] = src["cache_control"].clone();
    }
    block
}
fn relocate(blocks: &mut [Value], cc: &Value) {
    if !cc.is_object() {
        return;
    }
    if let Some(b) = blocks
        .iter_mut()
        .rev()
        .find(|b| matches!(kind(b), "text" | "tool_use"))
    {
        if b.get("cache_control").is_none() {
            b["cache_control"] = cc.clone();
        }
    }
}
pub fn normalize_model_name(model: &str, preserve_dots: bool) -> String {
    let model = if model.to_ascii_lowercase().starts_with("anthropic/") {
        &model[10..]
    } else {
        model
    };
    if !preserve_dots && model.to_ascii_lowercase().starts_with("claude-") {
        model.replace('.', "-")
    } else {
        model.into()
    }
}
pub fn sanitize_tool_id(id: &str) -> String {
    if id.is_empty() {
        return "tool_0".into();
    }
    id.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect()
}
fn schema(v: &Value, root: bool) -> Value {
    let Some(obj) = v.as_object() else {
        return if root {
            json!({"type":"object","properties":{}})
        } else {
            v.clone()
        };
    };
    let mut out = obj.clone();
    for keyword in ["oneOf", "anyOf", "allOf"] {
        if let Some(options) = obj.get(keyword).and_then(Value::as_array) {
            let kept: Vec<_> = options.iter().filter(|o| o["type"] != "null").collect();
            if kept.len() == 1 && options.len() > 1 {
                out.remove(keyword);
                if let Some(fields) = schema(kept[0], false).as_object() {
                    out.extend(fields.clone());
                }
            } else if root {
                out.remove(keyword);
                out.entry("type").or_insert(json!("object"));
            }
        }
    }
    if let Some(types) = out.get("type").and_then(Value::as_array) {
        let names: Vec<_> = types
            .iter()
            .filter_map(Value::as_str)
            .filter(|t| *t != "null")
            .map(str::to_owned)
            .collect();
        if names.len() == 1 {
            out.insert("type".into(), json!(names[0]));
        }
    }
    if root && out.is_empty() {
        out.insert("type".into(), json!("object"));
    }
    if let Some(props) = out.get_mut("properties").and_then(Value::as_object_mut) {
        for v in props.values_mut() {
            *v = schema(v, false);
        }
    } else if out.get("type").and_then(Value::as_str) == Some("object") {
        out.insert("properties".into(), json!({}));
    }
    if let Some(items) = out.get_mut("items") {
        *items = schema(items, false);
    }
    Value::Object(out)
}
pub fn convert_tools_to_anthropic(tools: &[Value]) -> Vec<Value> {
    let mut seen = HashSet::new();
    tools.iter().filter_map(|tool|{
        let f=&tool["function"];
        let name=s(&f["name"]);
        if !name.is_empty() && !seen.insert(name){return None;}
        Some(cache(json!({"name":name,"description":s(&f["description"]),"input_schema":schema(&f["parameters"],true)}),tool))
    }).collect()
}
fn image(url: &str) -> Value {
    let url = url.trim();
    let Some(raw) = url.strip_prefix("data:") else {
        return json!({"type":"image","source":{"type":"url","url":url}});
    };
    let Some((header, data)) = raw.split_once(',') else {
        return text("[image omitted: malformed data URL]");
    };
    let media = header.split(';').next().unwrap_or_default();
    let mime = match media {
        "image/jpg" | "" => "image/jpeg",
        v => v,
    };
    if !matches!(
        mime,
        "image/jpeg" | "image/png" | "image/webp" | "image/gif"
    ) || !header.contains(";base64")
    {
        return text(&format!(
            "[image omitted: {mime} is not a supported image format]"
        ));
    }
    let mime = if data.starts_with("iVBORw0KGgo") {
        "image/png"
    } else if data.starts_with("/9j/") {
        "image/jpeg"
    } else if data.starts_with("R0lGOD") {
        "image/gif"
    } else {
        mime
    };
    json!({"type":"image","source":{"type":"base64","media_type":mime,"data":data}})
}
fn part(b: &Value) -> Option<Value> {
    if b.is_null() {
        return None;
    }
    if let Some(t) = b.as_str() {
        return Some(text(t));
    }
    if !b.is_object() {
        return Some(text(&b.to_string()));
    }
    let block = match kind(b) {
        "text" | "input_text" => {
            let mut o = text(s(&b["text"]));
            if kind(b) == "text" && !list(&b["citations"]).is_empty() {
                o["citations"] = b["citations"].clone();
            }
            o
        }
        "image_url" | "input_image" => image(
            b["image_url"]
                .as_str()
                .unwrap_or_else(|| s(&b["image_url"]["url"])),
        ),
        _ => b.clone(),
    };
    Some(cache(block, b))
}
fn args(tc: &Value) -> Value {
    let raw = &tc["function"]["arguments"];
    match raw {
        Value::String(t) => serde_json::from_str(t).unwrap_or_else(|_| json!({})),
        Value::Null => json!({}),
        _ => raw.clone(),
    }
}
fn scrub(blocks: &mut Vec<Value>, fallback: &str) {
    let mut cc = Value::Null;
    blocks.retain(|b| {
        if blank(b) && b["cache_control"].is_object() {
            cc = b["cache_control"].clone();
        }
        !blank(b)
    });
    if blocks.is_empty() {
        blocks.push(text(fallback));
    }
    relocate(blocks, &cc);
}
pub fn assistant_replay_carrier(m: &Value) -> (bool, Vec<Value>) {
    let mut blocks = Vec::new();
    let mut dropped = false;
    let mut cc = Value::Null;
    for b in list(&m["anthropic_content_blocks"]) {
        let value = match kind(b) {
            "text" if !blank(b) => part(b),
            "thinking" => {
                let mut out = json!({"type":"thinking","thinking":s(&b["thinking"])});
                if !s(&b["signature"]).is_empty() {
                    out["signature"] = b["signature"].clone();
                }
                Some(out)
            }
            "redacted_thinking" if !s(&b["data"]).is_empty() => {
                Some(json!({"type":"redacted_thinking","data":b["data"]}))
            }
            "image" if b["source"].is_object() => {
                Some(json!({"type":"image","source":b["source"]}))
            }
            "tool_use" => {
                let id = sanitize_tool_id(s(&b["id"]));
                let input = list(&m["tool_calls"])
                    .iter()
                    .find(|tc| sanitize_tool_id(s(&tc["id"])) == id)
                    .map(args)
                    .or_else(|| b.get("input").cloned())
                    .unwrap_or_else(|| json!({}));
                Some(cache(
                    json!({"type":"tool_use","id":id,"name":s(&b["name"]),"input":input}),
                    b,
                ))
            }
            _ => None,
        };
        if let Some(block) = value {
            blocks.push(block);
        } else {
            dropped |= blank(b);
            if b["cache_control"].is_object() {
                cc = b["cache_control"].clone();
            }
        }
    }
    if (dropped || cc.is_object())
        && !blocks
            .iter()
            .any(|b| matches!(kind(b), "text" | "tool_use"))
    {
        blocks.push(text("(empty)"));
    }
    if blocks.is_empty() {
        return (
            false,
            list(&m["reasoning_details"])
                .iter()
                .filter(|b| thinking(b))
                .cloned()
                .collect(),
        );
    }
    relocate(&mut blocks, &cc);
    relocate(&mut blocks, &m["cache_control"]);
    if let Some(b) = list(&m["content"])
        .iter()
        .find(|b| b["cache_control"].is_object())
    {
        relocate(&mut blocks, &b["cache_control"]);
    }
    (true, blocks)
}
fn assistant(m: &Value) -> Vec<Value> {
    let (ordered, mut blocks) = assistant_replay_carrier(m);
    if ordered {
        return blocks;
    }
    let c = &m["content"];
    blocks.extend(list(c).iter().filter_map(part));
    if !s(c).trim().is_empty() {
        blocks.push(text(s(c)));
    }
    for tc in list(&m["tool_calls"]).iter().filter(|tc| tc.is_object()) {
        blocks.push(json!({"type":"tool_use","id":sanitize_tool_id(s(&tc["id"])),"name":s(&tc["function"]["name"]),"input":args(tc)}));
    }
    if m["reasoning_content"].is_string() && !blocks.iter().any(thinking) {
        blocks.insert(
            0,
            json!({"type":"thinking","thinking":m["reasoning_content"]}),
        );
    }
    scrub(&mut blocks, "(empty)");
    relocate(&mut blocks, &m["cache_control"]);
    blocks
}
fn tool_result(m: &Value) -> Value {
    let content = &m["content"];
    let multi = content["_multimodal"] == true;
    let raw = if multi { &content["content"] } else { content };
    let mut parts: Vec<_> = list(raw)
        .iter()
        .filter_map(part)
        .filter(|b| matches!(kind(b), "text" | "image"))
        .collect();
    if multi && parts.is_empty() && content["text_summary"].is_string() {
        parts.push(text(s(&content["text_summary"])));
    }
    if !multi
        && !parts.iter().any(|b| kind(b) == "image")
        && !list(raw)
            .iter()
            .any(|b| matches!(kind(b), "image_url" | "input_image"))
    {
        parts.clear();
        let stash = list(&m["_anthropic_content_blocks"]);
        if !stash.is_empty() && !s(content).trim().is_empty() {
            parts.push(text(s(content)));
        }
        parts.extend_from_slice(stash);
    }
    let payload = if !parts.is_empty() {
        scrub(&mut parts, "(no output)");
        Value::Array(parts)
    } else if content.is_null() || content == "" {
        json!("(no output)")
    } else if content.is_string() {
        content.clone()
    } else {
        Value::String(content.to_string())
    };
    cache(
        json!({"type":"tool_result","tool_use_id":sanitize_tool_id(s(&m["tool_call_id"])),"content":payload}),
        m,
    )
}

struct Turn {
    assistant: bool,
    blocks: Vec<Value>,
    invalid: bool,
    plain: bool,
}
fn evict(turns: &mut [Turn]) {
    let mut reserved = 0usize;
    let mut reserved_bytes = 0usize;
    let mut carriers = Vec::new();
    for (i, turn) in turns.iter().enumerate() {
        for (j, b) in turn.blocks.iter().enumerate() {
            if kind(b) == "image" {
                reserved += 1;
                reserved_bytes += s(&b["source"]["data"]).len();
            }
            if kind(b) != "tool_result" {
                continue;
            }
            let images: Vec<_> = list(&b["content"])
                .iter()
                .filter(|v| kind(v) == "image")
                .collect();
            if images.is_empty() {
                continue;
            }
            let bytes: usize = images.iter().map(|v| s(&v["source"]["data"]).len()).sum();
            carriers.push((i, j, images.len(), bytes));
        }
    }
    // Use the conservative limit when dimensions have not been verified.
    let mut retire = 0;
    for n in 1..=carriers.len() {
        let mut count = reserved;
        let mut bytes = reserved_bytes;
        let mut window = 0usize;
        for &(_, _, c, b) in carriers[..n].iter().rev() {
            count += c;
            bytes += b;
            if (count > 20 && reserved <= 20) || bytes > 24_000_000 {
                break;
            }
            window += 1;
        }
        let floor = n.min(3);
        if reserved > 20 && window >= floor {
            let q = (window - floor + 1).min(8);
            retire = retire.max((n - floor) / q * q);
        } else {
            let q = window.saturating_sub(floor).clamp(1, 8);
            retire = retire.max(((n - window).div_ceil(q) * q).min(n));
        }
    }
    for &(i, j, _, _) in carriers.iter().take(retire) {
        if let Some(items) = turns[i].blocks[j]["content"].as_array_mut() {
            for block in items.iter_mut().filter(|v| kind(v) == "image") {
                *block = text("[screenshot removed to save context]");
            }
        }
    }
}
pub fn convert_messages_to_anthropic(
    messages: &[Value],
    url: &str,
    model: &str,
) -> (Option<Value>, Vec<Value>) {
    let mut turns: Vec<Turn> = Vec::new();
    let mut system = None;
    for m in messages {
        let role = s(&m["role"]);
        let c = &m["content"];
        if role == "system" {
            system = Some(if !c.is_array() {
                c.clone()
            } else if !list(c).iter().any(|b| b["cache_control"].is_object()) {
                json!(list(c)
                    .iter()
                    .filter(|b| kind(b) == "text")
                    .map(|b| s(&b["text"]))
                    .collect::<Vec<_>>()
                    .join("\n"))
            } else {
                Value::Array(
                    list(c)
                        .iter()
                        .filter(|v| v.is_object())
                        .cloned()
                        .map(|mut b| {
                            if blank(&b) {
                                b["text"] = json!("(empty)");
                            }
                            b
                        })
                        .collect(),
                )
            });
            continue;
        }
        let mut plain = false;
        let mut blocks = match role {
            "assistant" => assistant(m),
            "tool" => {
                if let Some(prev) = turns.last_mut().filter(|t| {
                    !t.assistant && t.blocks.first().is_some_and(|b| kind(b) == "tool_result")
                }) {
                    prev.blocks.push(tool_result(m));
                    continue;
                }
                vec![tool_result(m)]
            }
            _ if c.is_array() => list(c).iter().filter_map(part).collect(),
            _ => {
                plain = true;
                vec![text(s(c))]
            }
        };
        if role != "assistant" {
            scrub(&mut blocks, "(empty message)");
        }
        turns.push(Turn {
            assistant: role == "assistant",
            blocks,
            invalid: false,
            plain,
        });
    }
    let mut surviving = HashSet::new();
    for i in 0..turns.len() {
        let (prefix, suffix) = turns.split_at_mut(i + 1);
        let t = &mut prefix[i];
        if !t.assistant {
            continue;
        }
        let before = t.blocks.len();
        t.blocks.retain(|b| {
            kind(b) != "tool_use"
                || suffix.first().is_some_and(|n| {
                    !n.assistant
                        && n.blocks
                            .iter()
                            .any(|r| kind(r) == "tool_result" && r["tool_use_id"] == b["id"])
                })
        });
        t.invalid = before != t.blocks.len();
        if t.blocks.is_empty() {
            t.blocks.push(text("(tool call removed)"));
        }
        surviving.extend(
            t.blocks
                .iter()
                .filter(|b| kind(b) == "tool_use")
                .map(|b| s(&b["id"]).to_owned()),
        );
    }
    let mut merged: Vec<Turn> = Vec::new();
    for mut t in turns {
        if !t.assistant {
            t.blocks
                .retain(|b| kind(b) != "tool_result" || surviving.contains(s(&b["tool_use_id"])));
            if t.blocks.is_empty() {
                t.blocks.push(text("(tool result removed)"));
            }
        }
        if let Some(prev) = merged.last_mut().filter(|p| p.assistant == t.assistant) {
            if t.assistant {
                t.blocks.retain(|b| !thinking(b));
            }
            prev.blocks.extend(t.blocks);
            prev.invalid |= t.invalid;
            prev.plain = false;
        } else {
            merged.push(t);
        }
    }
    if merged.first().is_some_and(|t| t.assistant) {
        merged.insert(
            0,
            Turn {
                assistant: false,
                blocks: vec![text("(empty)")],
                invalid: false,
                plain: false,
            },
        );
    }
    let route = anthropic_thinking_route(url, model);
    let preserve = route_replays_prior_thinking(route, model);
    let start = merged
        .iter()
        .rposition(|t| !t.assistant && !t.blocks.iter().any(|b| kind(b) == "tool_result"))
        .map_or(0, |i| i + 1)
        .min(
            merged
                .iter()
                .rposition(|t| t.assistant)
                .unwrap_or(merged.len()),
        );
    for (i, t) in merged.iter_mut().enumerate().filter(|(_, t)| t.assistant) {
        let strip = route != "native" || (i < start && !preserve);
        let invalid = t.invalid;
        t.blocks.retain_mut(|b| {
            if !thinking(b) {
                return true;
            }
            if strip {
                return false;
            }
            let key = if kind(b) == "thinking" {
                "signature"
            } else {
                "data"
            };
            if !invalid && !s(&b[key]).is_empty() {
                if let Some(o) = b.as_object_mut() {
                    o.remove("cache_control");
                }
                return true;
            }
            if !s(&b["thinking"]).is_empty() {
                *b = text(s(&b["thinking"]));
                return true;
            }
            false
        });
        scrub(
            &mut t.blocks,
            if strip {
                "(thinking elided)"
            } else {
                "(empty)"
            },
        );
    }
    evict(&mut merged);
    let result = merged
        .into_iter()
        .map(|t| {
            let role = if t.assistant { "assistant" } else { "user" };
            let content = if t.plain {
                t.blocks[0]["text"].clone()
            } else {
                Value::Array(t.blocks)
            };
            json!({"role":role,"content":content})
        })
        .collect();
    (system, result)
}

crate::native::inputs::fields! {
    Message {
        reasoning_details,
    }
    Msg {
        content,
        role,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Block {
        content,
        source,
        text,
        type_field ["type"],
    }
    Content {
        content || [],
        multimodal ["_multimodal"],
        text_summary,
    }
    Part {
        citations,
        image_url => {},
        text => "",
        type_field ["type"],
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Last {
        content,
        role,
    }
    Source {
        data,
    }
}

crate::native::inputs::required! {
    Block {
        content,
    }
    Content {
        text_summary,
    }
    Msg {
        content,
    }
    Nxt {
        content,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Blk {
        content,
    }
    Clean {
        id => "",
        type_field ["type"],
    }
    Fn {
        name => "",
    }
    ImageValue {
        url => "",
    }
    Normalized {
        properties,
        type_field ["type"],
    }
    Nxt {
        content,
        role,
    }
    Tc {
        function => {},
        id => "",
    }
}

crate::native::inputs::edits! {
    Normalized {
        setdefault_type_field insert ["type"] => "object",
    }
}

crate::native::inputs::assign! {
    Blk {
        set_content ["content"],
    }
    Block {
        set_citations ["citations"],
        set_content ["content"],
    }
    Clean {
        set_input ["input"],
    }
    Msg {
        set_content ["content"],
    }
    Out {
        set_cache_control ["cache_control"],
    }
}

crate::native::inputs::checks! {
    Clean {
        type_is_tool_use ["type"] eq => "tool_use",
    }
    Normalized {
        type_is_object ["type"] eq => "object",
    }
    Nxt {
        role_is_user ["role"] eq => "user",
    }
}
