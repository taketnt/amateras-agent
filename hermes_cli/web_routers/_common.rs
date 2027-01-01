//! Decode exactly once and reject ambiguous path or parameter representations.
use crate::hermes_cli::web_server::Fields;
fn decode(raw: &str, query: bool) -> Result<String, u16> {
    let mut out = Vec::with_capacity(raw.len());
    let mut bytes = raw.bytes();
    while let Some(b) = bytes.next() {
        let c = match b {
            b'%' => {
                let mut digit = || {
                    bytes
                        .next()
                        .and_then(|b| (b as char).to_digit(16))
                        .ok_or(400u16)
                };
                let decoded = (digit()? * 16 + digit()?) as u8;
                if !query && matches!(decoded, b'/' | b'\\' | b'%' | b'?' | b'#') {
                    return Err(400);
                }
                decoded
            }
            b'+' if query => b' ',
            _ => b,
        };
        out.push(c)
    }
    let s = String::from_utf8(out).map_err(|_| 400u16)?;
    if s.chars().any(char::is_control) {
        return Err(400);
    }
    Ok(s)
}
pub fn parse_target(raw: &str, prefix: &str) -> Result<(String, Fields), u16> {
    if raw.len() > 16384 {
        return Err(414);
    }
    if raw.contains(['#', '\\', ' ']) || !raw.starts_with('/') {
        return Err(400);
    }
    let (path, query) = raw.split_once('?').unwrap_or((raw, ""));
    let path = path
        .strip_prefix(prefix)
        .filter(|s| s.starts_with('/'))
        .ok_or(404u16)?;
    let path = decode(path, false)?;
    if path.contains("//") || path.split('/').any(|s| matches!(s, "." | "..")) {
        return Err(400);
    }
    let mut pairs = Fields::new();
    for pair in query.split('&').filter(|s| !s.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let k = decode(k, true)?;
        if k.is_empty() || pairs.len() >= 128 || pairs.insert(k, decode(v, true)?).is_some() {
            return Err(400);
        }
    }
    Ok((path, pairs))
}

/// Bind only declared fields. Unknown query keys remain available in the raw request.
pub fn bind(
    fields: &[crate::hermes_cli::web_server::Param],
    values: &Fields,
) -> Result<serde_json::Value, u16> {
    let mut out = serde_json::json!({});
    for p in fields {
        if let Some(s) = values.get(p.name).map(String::as_str).or(p.default) {
            out[p.name] = p.decode(s).ok_or(422u16)?;
        } else if p.required {
            return Err(422);
        }
    }
    Ok(out)
}

crate::native::patterns::compiled!(LEGACY_MASK_PATTERN, r#"\A(?:.{4}\.\.\..{4})\z"#);

pub const CORRUPT_STORE_WARN_INTERVAL_S: f64 = 300.0;

use crate::hermes_cli::{dashboard_auth::base::Source, web_deps::Invocation};
use serde_json::{json, Value};
pub fn settings_owner<'a>(call: &'a Invocation<'_>, default: &'a str) -> Result<&'a str, u16> {
    let p = call
        .principal
        .filter(|p| {
            p.valid() && matches!(p.source, Source::Session | Source::Bearer | Source::Native)
        })
        .ok_or(403u16)?;
    let body = call
        .json
        .and_then(|v| v["profile"].as_str())
        .filter(|s| !s.is_empty());
    let query = call.request.query.get("profile").map(String::as_str);
    if let Some(own) = p.profile.as_deref() {
        if [body, query].into_iter().flatten().any(|s| s != own) {
            return Err(403);
        }
    }
    let selected = body.or(query).or(p.profile.as_deref()).unwrap_or(default);
    if selected.is_empty()
        || selected.trim() != selected
        || selected.eq_ignore_ascii_case("all")
        || selected.chars().any(char::is_control)
    {
        return Err(403);
    }
    Ok(selected)
}
pub fn credential_preview(raw: &str) -> Value {
    let chars = raw.chars().filter(|c| !c.is_control()).collect::<Vec<_>>();
    if chars.is_empty() {
        return Value::Null;
    }
    let mask = if chars.len() < 12 {
        "***".to_string()
    } else {
        format!(
            "{}...{}",
            chars[..4].iter().collect::<String>(),
            chars[chars.len() - 4..].iter().collect::<String>()
        )
    };
    format!("«redacted:{mask}»").into()
}
pub fn is_preview(text: &str) -> bool {
    text.starts_with("«redacted")
        || text == "***"
        || text.chars().count() == 11 && text.chars().skip(4).take(3).eq("...".chars())
}
pub fn public_settings(value: &Value) -> Value {
    match value {
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(k, v)| {
                    let view = if crate::hermes_cli::config::is_secret_config_key(k) {
                        match v {
                            Value::String(s) => credential_preview(s),
                            Value::Null => Value::Null,
                            _ => json!("«redacted:***»"),
                        }
                    } else {
                        public_settings(v)
                    };
                    (k.clone(), view)
                })
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(public_settings).collect()),
        _ => value.clone(),
    }
}
/// Load the editable snapshot. Replace it atomically only if it has not changed.
pub trait ProfileSettings {
    /// Compare the snapshot and commit configuration and secret changes atomically.
    /// Stores without secret support must fail before replacing the configuration.
    fn replace_with_keys(
        &self,
        previous: &Value,
        next: &Value,
        keys: &std::collections::BTreeMap<String, String>,
    ) -> Result<(), u16> {
        if !keys.is_empty() {
            return Err(403);
        }
        self.replace(previous, next)
    }
    fn load(&self) -> Result<Value, u16>;
    fn replace(&self, previous: &Value, next: &Value) -> Result<(), u16>;
    fn managed(&self) -> bool {
        false
    }
}
impl ProfileSettings for super::save_gate::SaveGate<Value> {
    fn load(&self) -> Result<Value, u16> {
        self.read(Clone::clone)
    }
    fn replace(&self, previous: &Value, next: &Value) -> Result<(), u16> {
        self.save(|current| {
            if current != previous {
                return Err(409);
            }
            *current = next.clone();
            Ok(())
        })?
    }
}
pub fn edit_settings(
    store: &dyn ProfileSettings,
    edit: impl FnOnce(&mut Value) -> Result<Value, u16>,
) -> Result<Value, u16> {
    if store.managed() {
        return Err(409);
    }
    let before = store.load()?;
    if !before.is_object() {
        return Err(503);
    }
    let mut next = before.clone();
    let response = edit(&mut next)?;
    if before != next {
        store.replace(&before, &next)?
    }
    Ok(response)
}
pub fn section<'a>(root: &'a mut Value, key: &str) -> &'a mut Value {
    if !root[key].is_object() {
        root[key] = json!({})
    }
    &mut root[key]
}
