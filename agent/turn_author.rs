use serde_json::{json, Value};
use std::collections::HashMap;

pub const TURN_AUTHOR_ENV: &str = "AMATERAS_TURN_AUTHOR";
fn clean(s: &str) -> Option<String> {
    let value: String = s
        .chars()
        .filter(|c| {
            !c.is_control()
                && !matches!(*c as u32,
        0xe000..=0xf8ff|0xf0000..=0xffffd|0x100000..=0x10fffd|0xfdd0..=0xfdef)
                && (*c as u32 & 0xffff) < 0xfffe
        })
        .collect();
    let text = value.trim();
    (!text.is_empty()).then(|| text.chars().take(200).collect())
}
pub fn bot_author_id(profile: &str, origin: Option<&str>) -> String {
    match origin.map(str::trim).filter(|s| !s.is_empty()) {
        Some(host) => format!("bot:{host}/{profile}"),
        None => format!("bot:{profile}"),
    }
}
pub fn local_origin() -> String {
    std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .ok()
        .and_then(|v| clean(&v))
        .unwrap_or_default()
        .replace('/', "")
}
pub fn parse_turn_author(raw: &Value) -> Option<Value> {
    let parsed = raw
        .as_str()
        .and_then(|s| serde_json::from_str::<Value>(s).ok());
    let raw = parsed.as_ref().unwrap_or(raw);
    let mut id = raw["id"].as_str().and_then(clean);
    let name = raw["name"].as_str().and_then(clean);
    if id.is_none() && name.is_none() {
        return None;
    }
    let bot = match &raw["is_bot"] {
        Value::String(s) => matches!(s.trim().to_ascii_lowercase().as_str(), "true" | "1" | "yes"),
        Value::Bool(v) => *v,
        Value::Number(n) => n.as_i64().is_some_and(|v| v != 0) || n.as_u64().is_some_and(|v| v > 0),
        _ => false,
    };
    if let (Some(origin), Some(profile)) = (
        raw["origin"].as_str().and_then(clean),
        id.as_deref()
            .and_then(|v| v.strip_prefix("bot:"))
            .filter(|v| !v.contains('/')),
    ) {
        id = clean(&bot_author_id(profile, Some(&origin)));
    }
    let mut out = json!({"id":id,"name":name,"is_bot":bot});
    if let Some(n) = raw["hops"].as_u64().filter(|n| (1..=1000).contains(n)) {
        out["hops"] = json!(n);
    }
    Some(out)
}
pub fn turn_author_from_env(env: &HashMap<String, String>) -> Option<Value> {
    parse_turn_author(&Value::String(env.get(TURN_AUTHOR_ENV)?.clone()))
}
pub fn take_turn_author_from_env(env: &mut HashMap<String, String>) -> Option<Value> {
    parse_turn_author(&Value::String(env.remove(TURN_AUTHOR_ENV)?))
}
pub fn turn_author_env(author: &Value) -> HashMap<String, String> {
    HashMap::from([(TURN_AUTHOR_ENV.into(), author.to_string())])
}
pub fn a2a_key(author: &Value) -> Option<String> {
    let id = author["id"].as_str()?;
    (author["is_bot"] == true && !id.is_empty()).then(|| format!("a2a:{id}"))
}

pub const ORDERED_DROPPED_CATEGORIES: &[&str] = &["Cc", "Cs", "Cn", "Co"];
