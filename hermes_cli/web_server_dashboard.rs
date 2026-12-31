use serde_json::Value;
pub fn layer_hex<'a>(palette: &'a Value, key: &str, default: &'a str) -> &'a str {
    palette[key]["hex"]
        .as_str()
        .filter(|v| {
            v.strip_prefix('#').is_some_and(|s| {
                matches!(s.len(), 3 | 4 | 6 | 8) && s.bytes().all(|b| b.is_ascii_hexdigit())
            })
        })
        .unwrap_or(default)
}
