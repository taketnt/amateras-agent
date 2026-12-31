//! Shared argument semantics. Parsing never invokes a command handler.
use serde_json::{json, Value};
use std::{collections::BTreeSet, fmt::Write};

#[derive(Debug, PartialEq)]
pub enum Parsed {
    Help(String),
    Args(Value),
}
pub type ParseResult = Result<Parsed, String>;

fn items(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
pub fn matches_name(spec: &Value, name: &str) -> bool {
    spec["name"] == name || items(&spec["aliases"]).iter().any(|s| s == name)
}
fn key(arg: &Value) -> &str {
    arg["key"].as_str().unwrap_or_default()
}
fn arity(arg: &Value) -> &str {
    arg["n"].as_str().unwrap_or("1")
}
fn positional(arg: &Value) -> bool {
    items(&arg["flags"]).is_empty()
}
fn option(s: &str) -> bool {
    s.len() > 1 && s.starts_with('-') && s.parse::<f64>().is_err()
}
fn valid_channel(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 32
        && s.split('-').all(|p| {
            !p.is_empty()
                && p.bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        })
        && !matches!(s, "con" | "prn" | "aux" | "nul")
        && !(s.len() == 4
            && (s.starts_with("com") || s.starts_with("lpt"))
            && matches!(s.as_bytes()[3], b'1'..=b'9'))
}

fn scalar(arg: &Value, raw: &str) -> Result<Value, String> {
    let bad = || format!("invalid value for {}", key(arg));
    if !items(&arg["choices"]).is_empty() && !items(&arg["choices"]).iter().any(|v| v == raw) {
        return Err(bad());
    }
    match arg["type"].as_str().unwrap_or("str") {
        "int" => raw.parse::<i64>().map(Value::from).map_err(|_| bad()),
        "float" => raw
            .parse::<f64>()
            .ok()
            .filter(|n| n.is_finite())
            .map(Value::from)
            .ok_or_else(bad),
        "_non_negative_keep" if raw.bytes().all(|c| c.is_ascii_digit()) => {
            raw.parse::<u64>().map(Value::from).map_err(|_| bad())
        }
        "_catch_up_flag" => match raw {
            "on" => Ok(json!(true)),
            "off" => Ok(json!(false)),
            _ => Err(bad()),
        },
        "_json_object" => serde_json::from_str::<Value>(raw)
            .ok()
            .filter(Value::is_object)
            .ok_or_else(bad),
        "validate_name" if valid_channel(raw) => Ok(json!(raw)),
        "str" | "Path" => Ok(json!(raw)),
        _ => Err(bad()),
    }
}

fn assign(out: &mut Value, arg: &Value, raw: &[&str]) -> Result<(), String> {
    let name = key(arg);
    let value = match arg["action"].as_str().unwrap_or("store") {
        "store_true" => json!(true),
        "store_false" => json!(false),
        "store_const" => arg["const"].clone(),
        "count" => json!(out[name].as_u64().unwrap_or(0) + 1),
        action => {
            if raw.is_empty() && matches!(arity(arg), "1" | "+") {
                return Err(format!("missing value for {name}"));
            }
            let value = if matches!(arity(arg), "+" | "*" | "...") {
                Value::Array(
                    raw.iter()
                        .map(|word| scalar(arg, word))
                        .collect::<Result<_, _>>()?,
                )
            } else if let Some(word) = raw.first() {
                scalar(arg, word)?
            } else {
                arg["const"].clone()
            };
            if action == "append" {
                if out[name].is_null() {
                    out[name] = json!([]);
                }
                out[name]
                    .as_array_mut()
                    .ok_or("invalid append target")?
                    .push(value);
                return Ok(());
            }
            value
        }
    };
    out[name] = value;
    Ok(())
}

/// Expose the same lazily decoded tree to argument parsing and shell completion.
/// An optional child module contributes commands below the single root.
macro_rules! define_commands {
    ($spec:expr $(, $child:ident)?) => {
        pub fn commands() -> &'static [serde_json::Value] {
            static TREE: std::sync::OnceLock<Vec<serde_json::Value>> = std::sync::OnceLock::new();
            TREE.get_or_init(|| {
                let roots: Vec<serde_json::Value> =
                    serde_json::from_str($spec).expect(concat!("invalid argument schema in ",module_path!()));
                $(
                    let mut roots=roots;
                    roots[0]["children"].as_array_mut().expect("missing parent")
                        .extend_from_slice(super::$child::commands());
                )?
                roots
            })
        }
        pub fn parse(words:&[&str])->super::_shared::ParseResult {
            super::_shared::parse(commands(),words)
        }
    };
}
pub(crate) use define_commands;

fn metavar(arg: &Value) -> String {
    arg["metavar"]
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| key(arg).to_ascii_uppercase())
}

pub fn usage(spec: &Value, path: &str) -> String {
    let mut text = format!("usage: amateras {path}");
    for arg in items(&spec["args"]) {
        if arg["hidden"] == true {
            continue;
        }
        let flags = items(&arg["flags"]);
        let required =
            arg["required"] == true || (positional(arg) && matches!(arity(arg), "1" | "+"));
        let mut label = if positional(arg) {
            metavar(arg)
        } else {
            let mut s = flags
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join("/");
            if arg["action"].is_null() || arg["action"] == "append" {
                s.push(' ');
                s.push_str(&metavar(arg));
            }
            s
        };
        if matches!(arity(arg), "+" | "*" | "...") {
            label.push_str("...");
        }
        if required {
            let _ = write!(text, " {label}");
        } else {
            let _ = write!(text, " [{label}]");
        }
    }
    let children = items(&spec["children"]);
    if !children.is_empty() {
        text.push_str(" <action>");
    }
    if let Some(help) = spec["help"].as_str().filter(|s| !s.is_empty()) {
        let _ = write!(text, "\n{help}");
    }

    if let Some(detail) = spec["description"].as_str().filter(|s| !s.is_empty()) {
        let _ = write!(text, "\n{detail}");
    }
    if !items(&spec["aliases"]).is_empty() {
        let aliases = items(&spec["aliases"])
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(", ");
        let _ = write!(text, "\nAliases: {aliases}");
    }
    let mut heading = false;
    for arg in items(&spec["args"]).iter().filter(|a| a["hidden"] != true) {
        let mut details = Vec::new();
        if let Some(help) = arg["help"].as_str().filter(|s| !s.is_empty()) {
            details.push(help.to_owned());
        }
        let choices = items(&arg["choices"]);
        if !choices.is_empty() {
            let values = choices
                .iter()
                .filter(|v| **v != "telemetry")
                .map(|v| {
                    v.as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| v.to_string())
                })
                .collect::<Vec<_>>()
                .join(", ");
            if !values.is_empty() {
                details.push(format!("Choices: {values}"));
            }
        }
        if arg["required"] == true || positional(arg) && matches!(arity(arg), "1" | "+") {
            details.push("Required".into());
        }
        if arg["action"] == "append" {
            details.push("Repeatable".into());
        }
        if let Some(kind) = arg["type"].as_str() {
            if let Some(label) = match kind {
                "int" => Some("integer"),
                "float" => Some("number"),
                "Path" => Some("path"),
                "_non_negative_keep" => Some("nonnegative integer"),
                "_json_object" => Some("JSON object"),
                "_catch_up_flag" => Some("on/off"),
                _ => None,
            } {
                details.push(label.to_owned())
            }
        }
        if details.is_empty() {
            continue;
        }
        if !heading {
            text.push_str("\n\nArguments:");
            heading = true
        }
        let label = if positional(arg) {
            metavar(arg)
        } else {
            items(&arg["flags"])
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        };
        let _ = write!(text, "\n  {label:22} {}", details.join("  "));
    }
    if !children.is_empty() {
        text.push_str("\n\nActions:");
    }
    for child in children {
        let _ = write!(
            text,
            "\n  {:20} {}",
            child["name"].as_str().unwrap_or_default(),
            child["help"].as_str().unwrap_or_default()
        );
    }
    text
}

fn level(
    spec: &Value,
    path: &str,
    words: &[&str],
    out: &mut Value,
) -> Result<Option<String>, String> {
    let args = items(&spec["args"]);
    let children = items(&spec["children"]);
    let dest = spec["dest"].as_str().unwrap_or("");
    if !dest.is_empty() {
        out[dest] = Value::Null;
    }
    if let Some(defaults) = spec["defaults"].as_object() {
        for (k, v) in defaults {
            out[k.as_str()] = v.clone();
        }
    }
    let mut seen = BTreeSet::new();
    let mut values = Vec::new();
    let mut literal = false;
    let mut child = None;
    let mut i = 0;
    while let Some(&word) = words.get(i) {
        i += 1;
        if !literal && word == "--" {
            literal = true;
            continue;
        }
        if !literal && matches!(word, "-h" | "--help") {
            return Ok(Some(usage(spec, path)));
        }
        if literal || !option(word) {
            if !children.is_empty() {
                let action = children
                    .iter()
                    .find(|a| matches_name(a, word))
                    .ok_or_else(|| format!("unknown {path} action"))?;
                child = Some((action, word));
                break;
            }
            values.push(word);
            continue;
        }
        let (flag, inline) = word
            .split_once('=')
            .map_or((word, None), |(f, v)| (f, Some(v)));
        let (index, arg) = args
            .iter()
            .enumerate()
            .find(|(_, a)| items(&a["flags"]).iter().any(|v| v == flag))
            .ok_or_else(|| format!("unknown option for {path}: {flag}"))?;
        seen.insert(index);
        if matches!(
            arg["action"].as_str(),
            Some("count" | "store_const" | "store_true" | "store_false")
        ) {
            if inline.is_some() {
                return Err(format!("{flag} does not take a value"));
            }
            assign(out, arg, &[])?;
            continue;
        }
        if let Some(value) = inline {
            assign(out, arg, &[value])?;
            continue;
        }
        let start = i;
        if arity(arg) == "..." {
            i = words.len();
        } else {
            while i < words.len() && !option(words[i]) {
                i += 1;
                if matches!(arity(arg), "1" | "?") {
                    break;
                }
            }
        }
        assign(out, arg, &words[start..i])?;
    }
    for (i, a) in args.iter().enumerate() {
        if !positional(a) && a["required"] == true && !seen.contains(&i) {
            return Err(format!("{} is required", key(a)));
        }
    }
    for group in items(&spec["groups"]) {
        let count = items(&group["members"])
            .iter()
            .filter_map(Value::as_u64)
            .filter(|n| seen.contains(&(*n as usize)))
            .count();
        if count > 1 || (count == 0 && group["required"] == true) {
            return Err(format!("invalid mutually exclusive options for {path}"));
        }
    }
    let positions: Vec<_> = args.iter().filter(|a| positional(a)).collect();
    let mut used = 0;
    for (i, arg) in positions.iter().enumerate() {
        let remaining = positions[i + 1..]
            .iter()
            .filter(|a| matches!(arity(a), "1" | "+"))
            .count();
        let avail = values.len().saturating_sub(used + remaining);
        let count = if matches!(arity(arg), "+" | "*" | "...") {
            avail
        } else {
            avail.min(1)
        };
        if count != 0 || matches!(arity(arg), "1" | "+") {
            assign(out, arg, &values[used..used + count])?;
        }
        used += count;
    }
    if used != values.len() {
        return Err(format!("unexpected arguments for {path}"));
    }
    if let Some((sub, name)) = child {
        if !dest.is_empty() {
            out[dest] = json!(name);
        }
        return level(sub, &format!("{path} {name}"), &words[i..], out);
    }
    if spec["required"] == true {
        return Err(format!("{path} requires an action"));
    }
    Ok(None)
}

pub fn parse(commands: &[Value], words: &[&str]) -> ParseResult {
    let (&command, tail) = words.split_first().ok_or("command required")?;
    let spec = commands
        .iter()
        .find(|s| matches_name(s, command))
        .ok_or("unknown command")?;
    let mut out = json!({"command":command});
    if let Some(text) = level(spec, command, tail, &mut out)? {
        return Ok(Parsed::Help(text));
    }
    Ok(Parsed::Args(out))
}
