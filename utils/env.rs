//! Read environment settings and normalize proxy values without opening connections.
use serde_json::Value;
use std::{collections::BTreeMap, env, net::Ipv6Addr, str::FromStr};

pub const TRUTHY_STRINGS: &[&str] = &["1", "true", "yes", "on"];
pub(crate) fn truthy_token(text: &str) -> bool {
    TRUTHY_STRINGS
        .iter()
        .any(|v| v.eq_ignore_ascii_case(text.trim()))
}

pub fn is_truthy_value(value: &Value, default: bool) -> bool {
    match value {
        Value::Null => default,
        Value::Bool(v) => *v,
        Value::Number(v) => v.as_f64() != Some(0.0),
        Value::String(v) => truthy_token(v),
        Value::Array(v) => !v.is_empty(),
        Value::Object(v) => !v.is_empty(),
    }
}

pub fn env_var_enabled(name: &str, default: &str) -> bool {
    truthy_token(env::var(name).as_deref().unwrap_or(default))
}

fn number<T: FromStr>(raw: &str, default: T) -> T {
    let text = raw.trim();
    if !text.contains('_') {
        return text.parse().unwrap_or(default);
    }
    let bytes = text.as_bytes();
    for (index, &ch) in bytes.iter().enumerate() {
        if ch == b'_'
            && (index == 0
                || !bytes[index - 1].is_ascii_digit()
                || !bytes.get(index + 1).is_some_and(u8::is_ascii_digit))
        {
            return default;
        }
    }
    text.replace('_', "").parse().unwrap_or(default)
}
pub fn env_int(key: &str, default: i64) -> i64 {
    number(&env::var(key).unwrap_or_default(), default)
}
pub fn env_float(key: &str, default: f64) -> f64 {
    number(&env::var(key).unwrap_or_default(), default)
}

pub fn normalize_proxy_url(proxy_url: Option<&str>) -> Option<String> {
    let candidate = proxy_url?.trim();
    if candidate.is_empty() {
        return None;
    }
    if candidate
        .get(..8)
        .is_some_and(|s| s.eq_ignore_ascii_case("socks://"))
    {
        return Some(format!("socks5://{}", &candidate[8..]));
    }
    Some(if candidate.contains("://") {
        candidate.into()
    } else {
        format!("http://{candidate}")
    })
}

fn bare_ipv6_literal(entry: &str) -> Option<&str> {
    let ip = if let Some(rest) = entry.strip_prefix('[') {
        let (ip, suffix) = rest.split_once(']')?;
        if !suffix.is_empty() && !suffix.starts_with([':', '/']) {
            return None;
        }
        ip
    } else {
        let (ip, prefix) = entry.split_once('/')?;
        if prefix.is_empty() || !prefix.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        ip
    };
    ip.parse::<Ipv6Addr>().ok().map(|_| ip)
}

/// Preserve the exact original separators unless an IPv6 entry changes.
pub fn sanitize_no_proxy_entries(value: Option<&str>) -> String {
    let raw = value.unwrap_or_default();
    let entries = raw
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|v| !v.is_empty())
        .collect::<Vec<_>>();
    if entries.contains(&"*") {
        return raw.into();
    }
    let mut rewritten = Vec::new();
    for &entry in &entries {
        match bare_ipv6_literal(entry) {
            Some(ip) if !rewritten.contains(&ip) => rewritten.push(ip),
            Some(_) => {}
            None => rewritten.push(entry),
        }
    }
    if rewritten == entries {
        raw.into()
    } else {
        rewritten.join(",")
    }
}

/// Normalize the caller's environment map in place. This avoids mutating the
/// process environment while other threads may be reading it.
pub fn normalize_proxy_env_vars(vars: &mut BTreeMap<String, String>) {
    for name in [
        "HTTPS_PROXY",
        "HTTP_PROXY",
        "ALL_PROXY",
        "https_proxy",
        "http_proxy",
        "all_proxy",
    ] {
        if let Some(value) = vars.get_mut(name) {
            if let Some(url) = normalize_proxy_url(Some(value)) {
                *value = url
            }
        }
    }
    for name in ["NO_PROXY", "no_proxy"] {
        if let Some(value) = vars.get_mut(name) {
            *value = sanitize_no_proxy_entries(Some(value))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn truthy_only_defaults_on_null() {
        assert!(is_truthy_value(&Value::Null, true));
        assert!(!is_truthy_value(&json!("unknown"), true));
        assert!(is_truthy_value(&json!([false]), false));
        assert!(!is_truthy_value(&json!({}), true));
        assert!(is_truthy_value(&json!(" YES "), false));
    }
    #[test]
    fn numbers_accept_separators_only_between_digits() {
        assert_eq!(number(" -1_000 ", 42), -1000);
        assert_eq!(number("2.5e+1", 0.0), 25.0);
        for invalid in ["", "_1", "1_.5", "1__0", "7_", "x"] {
            assert_eq!(number(invalid, 42.0), 42.0)
        }
        assert!(number("NaN", 0.0f64).is_nan());
    }
    #[test]
    fn proxy_map_normalizes_supported_keys_only() {
        let mut vars = BTreeMap::from([
            ("http_proxy".into(), " SoCkS://localhost:123 ".into()),
            ("HTTPS_PROXY".into(), " corp:456 ".into()),
            (
                "no_proxy".into(),
                "[::1]:8080,::1/128  foo [2001:DB8::1]/64".into(),
            ),
            ("OTHER_PROXY".into(), "local".into()),
        ]);
        normalize_proxy_env_vars(&mut vars);
        assert_eq!(vars["http_proxy"], "socks5://localhost:123");
        assert_eq!(vars["HTTPS_PROXY"], "http://corp:456");
        assert_eq!(vars["no_proxy"], "::1,foo,2001:DB8::1");
        assert_eq!(vars["OTHER_PROXY"], "local");
        for raw in [
            "  *  [::1] ",
            "[127.0.0.1],  x ,,, [bad]",
            "::1/xyz",
            "[::2]bad",
            "  ",
        ] {
            assert_eq!(sanitize_no_proxy_entries(Some(raw)), raw);
        }
        assert_eq!(normalize_proxy_url(Some("  ")), None);
    }
}
