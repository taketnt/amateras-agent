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
