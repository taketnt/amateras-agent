//! User-mediated MCP forms. No ambient asker or automatic model invocation.
use super::policy::{is_secret_argument_name, McpPolicy};
use crate::{
    approval::{context::ApprovalContext, preapproved},
    cron::jobs_time::{parse_aware, parse_iso},
};
use serde_json::{json, Value};

#[derive(Clone, Debug)]
pub struct FormField {
    pub name: String,
    pub label: String,
    pub kind: String,
    pub required: bool,
    pub options: Vec<(Value, String)>,
    pub spec: Value,
}
fn plain(v: &Value) -> String {
    v.as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| v.to_string())
}
fn options(spec: &Value) -> Vec<(Value, String)> {
    if let Some(items) = spec["enum"].as_array() {
        return items
            .iter()
            .enumerate()
            .map(|(i, v)| {
                (
                    v.clone(),
                    spec["enumNames"][i]
                        .as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| plain(v)),
                )
            })
            .collect();
    }
    spec["oneOf"]
        .as_array()
        .or_else(|| spec["anyOf"].as_array())
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let v = item.get("const")?;
            Some((
                v.clone(),
                item["title"]
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| plain(v)),
            ))
        })
        .collect()
}
pub fn parse_form(schema: &Value) -> Result<Vec<FormField>, &'static str> {
    if !schema.is_object() || schema.get("type").is_some_and(|t| t != "object") {
        return Err("Invalid form schema");
    }
    let empty = serde_json::Map::new();
    let props = match schema.get("properties") {
        None => &empty,
        Some(v) => v.as_object().ok_or("Invalid properties")?,
    };
    let required = match schema.get("required") {
        None => vec![],
        Some(v) => v
            .as_array()
            .ok_or("Invalid required fields")?
            .iter()
            .map(|v| {
                v.as_str()
                    .filter(|k| props.contains_key(*k))
                    .ok_or("Unknown field")
            })
            .collect::<Result<Vec<_>, _>>()?,
    };
    if props.len() > 64 {
        return Err("Too many fields");
    }
    props
        .iter()
        .map(|(name, spec)| {
            let label = spec["title"].as_str().unwrap_or(name);
            if name.is_empty()
                || !spec.is_object()
                || is_secret_argument_name(name)
                || is_secret_argument_name(label)
                || spec["format"] == "password"
                || spec["writeOnly"] == true
            {
                return Err("Sensitive or invalid field");
            }
            let ty = spec["type"].as_str().unwrap_or("string");
            let opts = options(if ty == "array" { &spec["items"] } else { spec });
            if opts
                .iter()
                .any(|(v, _)| v.is_array() || v.is_object() || v.is_null())
            {
                return Err("Invalid choice");
            }
            let kind = match ty {
                "array" if !opts.is_empty() => "multi",
                _ if !opts.is_empty() => "enum",
                "string" | "number" | "integer" | "boolean"
                    if ["enum", "oneOf", "anyOf"]
                        .iter()
                        .all(|k| spec.get(*k).is_none()) =>
                {
                    ty
                }
                _ => return Err("Unsupported field type"),
            };
            Ok(FormField {
                name: name.clone(),
                label: label.to_owned(),
                kind: kind.into(),
                options: opts,
                required: required.contains(&name.as_str()),
                spec: spec.clone(),
            })
        })
        .collect()
}
fn choice(f: &FormField, raw: &Value) -> Result<Value, &'static str> {
    let input = plain(raw);
    let s = input.trim();
    for (v, label) in &f.options {
        if label == s || plain(v) == s {
            return Ok(v.clone());
        }
    }
    let mut matched = f.options.iter().filter(|(v, label)| {
        label.to_lowercase() == s.to_lowercase() || plain(v).to_lowercase() == s.to_lowercase()
    });
    let first = matched.next().ok_or("Unknown option")?;
    if matched.next().is_some() {
        return Err("Ambiguous choice");
    }
    Ok(first.0.clone())
}
fn check_size(spec: &Value, len: usize, min: &str, max: &str) -> Result<(), &'static str> {
    if spec[min].as_u64().is_some_and(|m| (len as u64) < m)
        || spec[max].as_u64().is_some_and(|m| len as u64 > m)
    {
        return Err("Length outside allowed range");
    }
    Ok(())
}
pub fn coerce_answer(f: &FormField, raw: &Value) -> Result<Option<Value>, &'static str> {
    let spec = &f.spec;
    let raw = if raw.is_null()
        || raw.as_str().is_some_and(|s| s.trim().is_empty())
        || raw.as_array().is_some_and(Vec::is_empty)
    {
        if !spec["default"].is_null() {
            &spec["default"]
        } else if f.required {
            return Err("Required field");
        } else {
            return Ok(None);
        }
    } else {
        raw
    };
    if raw.is_object() || (raw.is_array() && f.kind != "multi") {
        return Err("Invalid answer type");
    }
    let input = plain(raw);
    let s = input.trim();
    let value = match f.kind.as_str() {
        "enum" => choice(f, raw)?,
        "multi" => {
            let items: Vec<Value> = if let Some(a) = raw.as_array() {
                a.clone()
            } else if s.starts_with('[') {
                serde_json::from_str(s).map_err(|_| "Invalid choice list")?
            } else {
                s.split(',').map(|p| json!(p.trim())).collect()
            };
            check_size(spec, items.len(), "minItems", "maxItems")?;
            let mut values = vec![];
            for item in items {
                let value = choice(f, &item)?;
                if values.contains(&value) {
                    return Err("Repeated choice");
                }
                values.push(value);
            }
            Value::Array(values)
        }
        "boolean" => match s.to_ascii_lowercase().as_str() {
            "yes" | "true" | "1" | "on" | "y" | "t" => json!(true),
            "no" | "false" | "0" | "off" | "n" | "f" => json!(false),
            _ => return Err("Expected yes or no"),
        },
        "number" | "integer" => {
            let n = s.parse::<f64>().map_err(|_| "Invalid number")?;
            if !n.is_finite()
                || spec["minimum"].as_f64().is_some_and(|v| n < v)
                || spec["maximum"].as_f64().is_some_and(|v| n > v)
            {
                return Err("Number outside allowed range");
            }
            if f.kind == "integer" {
                if let Ok(i) = s.parse::<i64>() {
                    json!(i)
                } else if n.fract() == 0. && n.abs() < 9007199254740992. {
                    json!(n as i64)
                } else {
                    return Err("Whole number required");
                }
            } else {
                json!(n)
            }
        }
        "string" => {
            check_size(spec, s.chars().count(), "minLength", "maxLength")?;
            let valid = match spec["format"].as_str() {
                Some("email") => {
                    s.split_once('@')
                        .is_some_and(|(a, b)| !a.is_empty() && !b.is_empty() && !b.contains('@'))
                        && !s.contains(char::is_whitespace)
                }
                Some("uri") => {
                    s.split_once(':').is_some_and(|(a, b)| {
                        !a.is_empty()
                            && !b.is_empty()
                            && a.starts_with(|c: char| c.is_ascii_alphabetic())
                    }) && !s.contains(char::is_whitespace)
                }
                Some("date") => s.len() == 10 && parse_iso(&format!("{s}T00:00:00Z")).is_some(),
                Some("date-time") => s.contains(['T', 't']) && parse_aware(s).is_some(),
                None => true,
                _ => false,
            };
            if !valid {
                return Err("Invalid field format");
            }
            json!(s)
        }
        _ => return Err("Unknown field"),
    };
    Ok(Some(value))
}
pub fn ask_form(
    policy: &mut McpPolicy,
    ctx: &ApprovalContext,
    request: &Value,
    mut ask: impl FnMut(&[Value]) -> Value,
    ended: impl Fn() -> bool,
) -> Value {
    let decline = json!({"action":"decline"});
    let cancel = json!({"action":"cancel"});
    if ended() {
        return cancel;
    }
    if ctx.no_user_can_answer()
        || preapproved::refuse(&ctx.session_key, "connector request", policy.server()).is_some()
        || request.get("mode").is_some_and(|v| v != "form")
        || request.get("url").is_some()
    {
        return decline;
    }
    let Some(message) = request["message"].as_str().filter(|s| !s.trim().is_empty()) else {
        return decline;
    };
    let Ok(fields) = parse_form(&request["requestedSchema"]) else {
        return decline;
    };
    if policy
        .authorize_utility(ctx, "elicitation", request)
        .is_err()
    {
        return decline;
    }
    let header=format!("MCP server {} asks: {message}\nResponses are returned to this server. Never provide credentials.",policy.server());
    if fields.is_empty() {
        let reply = ask(&[
            json!({"qid":"q0","question":header,"choices":["Yes","No"],"multi_select":false}),
        ]);
        if ended() || reply["outcome"] != "submitted" {
            return cancel;
        }
        return if reply["answers"]["q0"] == "Yes" {
            json!({"action":"accept","content":{}})
        } else {
            decline
        };
    }
    let mut content = json!({});
    for batch in fields.chunks(4) {
        let mut pending = batch.iter().map(|f| (f, "")).collect::<Vec<_>>();
        for _ in 0..3 {
            if ended() {
                return cancel;
            }
            let questions=pending.iter().enumerate().map(|(i,(f,error))|{
                let choices=if f.kind=="boolean"{vec!["Yes","No"]}else{f.options.iter().map(|(_,label)|label.as_str()).collect()};
                json!({"qid":format!("q{i}"),"question":format!("{}\n{} ({}) {} {}",header,f.label,f.kind,f.spec["description"].as_str().unwrap_or(""),error),
                    "choices":choices,"choices_offered":!choices.is_empty(),"multi_select":f.kind=="multi","required":f.required,"default":f.spec["default"]})
            }).collect::<Vec<_>>();
            let reply = ask(&questions);
            if ended() {
                return cancel;
            }
            if matches!(
                reply["outcome"].as_str(),
                Some("decline" | "declined" | "skipped")
            ) {
                return decline;
            }
            if reply["outcome"] != "submitted" || !reply["answers"].is_object() {
                return cancel;
            }
            let mut retry = vec![];
            for (i, (f, _)) in pending.into_iter().enumerate() {
                match coerce_answer(f, &reply["answers"][format!("q{i}")]) {
                    Ok(Some(v)) => content[&f.name] = v,
                    Ok(None) => {}
                    Err(e) => retry.push((f, e)),
                }
            }
            pending = retry;
            if pending.is_empty() {
                break;
            }
        }
        if !pending.is_empty() {
            return decline;
        }
    }
    if ended() {
        cancel
    } else if content == json!({}) {
        decline
    } else {
        json!({"action":"accept","content":content})
    }
}

crate::hermes_cli::config::readers! {
    Config {
        max_rpm => 10,
        max_tokens_cap => 4096,
        max_tool_rounds => 5,
        expose_client_tools,
        model,
        allowed_models => [],
        log_level => "info",
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct FormOutcome {
        action: String,
        content: Option<serde_json::Map<String, serde_json::Value>> => null,
    }
}

pub fn lookup_unsubmitted(key: &str) -> Option<&'static str> {
    match key {
        "cancelled" | "timed_out" => Some("cancel"),
        "undelivered" => Some("decline"),
        _ => None,
    }
}

crate::native::patterns::compiled!(EMAIL_PATTERN, r#"^[^@\s]+@[^@\s]+\.[^@\s]+$"#);

crate::native::patterns::compiled!(URI_PATTERN, r#"^[A-Za-z][A-Za-z0-9+.-]*:\S+$"#);

crate::native::patterns::compiled!(RFC3339_DATE_PATTERN, r#"^\d{4}-\d{2}-\d{2}$"#);

crate::native::patterns::compiled!(
    RFC3339_DATE_TIME_PATTERN,
    r#"\A(?:^\d{4}-\d{2}-\d{2}[Tt ]\d{2}:\d{2}:\d{2}(\.\d+)?([Zz]|[+-]\d{2}:\d{2})$)"#
);

crate::native::inputs::fields! {
    @module result_inputs;
    Choice {
        const_field ["const"],
    }
    Reply {
        answers || {},
        outcome || "submitted",
    }
}

pub const MAX_REASKS: usize = 2;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Schema {
        properties,
        required,
    }
    Spec {
        any_of ["anyOf"] || [],
        default_field ["default"],
        enum_field ["enum"],
        enum_names ["enumNames"],
        format,
        items,
        title,
    }
}

crate::native::inputs::required! {
    Spec {
        format,
        maximum,
        minimum,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Choice {
        const_field ["const"],
    }
    Choices {
        allow_once ["allow_once"],
    }
    Spec {
        maximum ["maximum"],
        minimum ["minimum"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Spec {
        oneof_or_anyof ["oneOf", "anyOf"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        allowed_models => [],
        expose_client_tools,
        log_level => "info",
        max_rpm => 10,
        max_tokens_cap => 4096,
        max_tool_rounds => 5,
        model,
    }
}

crate::native::inputs::assign! {
    MsgDict {
        set_content ["content"],
    }
}

crate::native::inputs::checks! {
    Spec {
        has_format ["format"] truthy,
        type_is_array ["type"] eq => "array",
        type_is_boolean ["type"] eq => "boolean",
    }
}

crate::native::inputs::normalized! {
    Config {
        log_level_lower ["log_level"] lower true false => "info",
    }
}
