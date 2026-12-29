//! CLI presentation of local settings.
use serde_json::Value;

pub fn humanize_key(key: &str) -> String {
    let mut spaced = String::new();
    let mut chars = key.chars().peekable();
    let mut prev = ' ';
    while let Some(c) = chars.next() {
        if c.is_ascii_uppercase()
            && (prev.is_ascii_lowercase()
                || prev.is_ascii_digit()
                || (prev.is_ascii_uppercase()
                    && chars.peek().is_some_and(char::is_ascii_lowercase)))
        {
            spaced.push(' ');
        }
        spaced.push(if "_.-/".contains(c) { ' ' } else { c });
        prev = c;
    }
    spaced
        .split_whitespace()
        .enumerate()
        .map(|(i, s)| {
            let word = s.to_lowercase();
            match word.as_str() {
                "ids" => "IDs".into(),
                "oauth" => "OAuth".into(),
                "urls" => "URLs".into(),
                "ai" | "api" | "cpu" | "css" | "dns" | "gpu" | "html" | "http" | "https" | "id"
                | "ip" | "json" | "llm" | "mcp" | "sql" | "ssh" | "ssl" | "tls" | "tts" | "ui"
                | "uri" | "url" | "xml" => word.to_uppercase(),
                _ if i == 0 => {
                    let mut chars = word.chars();
                    let first = chars.next().unwrap_or_default().to_uppercase();
                    format!("{first}{}", chars.as_str())
                }
                _ => word,
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn masked(field: &Value) -> bool {
    field["masked"] == true || field["type"] == "secret"
}

pub fn display_value(field: &Value) -> String {
    if masked(field) {
        return if field["has_value"] == true {
            "set"
        } else {
            "not set"
        }
        .into();
    }
    match &field["value"] {
        Value::Null => "not set".into(),
        Value::String(s) if s.is_empty() => "not set".into(),
        Value::String(s) => s.clone(),
        Value::Bool(true) => "on".into(),
        Value::Bool(false) => "off".into(),
        other => other.to_string(),
    }
}

pub fn missing_required(fields: &[Value]) -> Vec<&str> {
    fields
        .iter()
        .filter(|f| {
            f["required"] == true
                && if masked(f) || f["type"] == "env" {
                    f["has_value"] != true
                } else {
                    f["value"].is_null() || f["value"] == ""
                }
        })
        .filter_map(|f| f["label"].as_str())
        .collect()
}

pub fn parse_json_value(raw: &str) -> Result<Value, String> {
    let v: Value = serde_json::from_str(raw).map_err(|e| e.to_string())?;
    if v.is_array() || v.is_object() {
        Ok(v)
    } else {
        Err("expected a list or mapping".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn labels_and_presence() {
        assert_eq!(humanize_key("apiURL.http_ids"), "API URL HTTP IDs");
        let fields = [
            json!({"required":true,"label":"Flag","value":false}),
            json!({"required":true,"label":"Token","type":"secret","value":"hidden"}),
        ];
        assert_eq!(missing_required(&fields), ["Token"]);
        assert_eq!(display_value(&fields[1]), "not set");
        assert!(parse_json_value("42").is_err());
    }
}
