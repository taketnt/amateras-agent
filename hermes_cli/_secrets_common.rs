//! Local-only presentation and credential input checks. No secret backend is launched.
use super::config_credential_values::refuse_redacted_env_value;
use serde_json::{json, Value};

pub fn console_safe(text: &str) -> String {
    let mut out = String::new();
    for c in text
        .chars()
        .filter(|c| !c.is_control() || matches!(*c, '\n' | '\t'))
    {
        if c == '[' || c == '\\' {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

pub fn yn(value: bool) -> &'static str {
    if value {
        "[green]yes[/green]"
    } else {
        "[dim]no[/dim]"
    }
}

pub fn section_cfg(config: &Value, section: &str) -> Value {
    config["secrets"][section]
        .as_object()
        .cloned()
        .map(Value::Object)
        .unwrap_or_else(|| json!({}))
}

pub fn cfg_str<'a>(cfg: &'a Value, key: &str) -> &'a str {
    cfg[key].as_str().unwrap_or("").trim()
}

pub fn require_enabled(cfg: &Value) -> Result<(), &'static str> {
    if cfg["enabled"] == true {
        Ok(())
    } else {
        Err("secret source is disabled")
    }
}

pub fn prompt_index(
    count: usize,
    allow_empty: bool,
    mut read: impl FnMut() -> Option<String>,
) -> Option<usize> {
    while let Some(line) = read() {
        let raw = line.trim();
        if allow_empty && raw.is_empty() {
            return Some(0);
        }
        if let Ok(i) = raw.parse::<usize>() {
            if (1..=count).contains(&i) {
                return Some(i);
            }
        }
    }
    None
}

pub fn validate_local_input<'a>(key: &str, input: &'a str) -> Result<&'a str, String> {
    let token = input.trim();
    if token.is_empty() || token.chars().any(char::is_control) {
        return Err("invalid local input".into());
    }
    refuse_redacted_env_value(key, token, &[])?;
    Ok(token)
}

pub fn disable_secret_source(
    cfg: &mut Value,
    section: &str,
    save: impl FnOnce(&Value) -> Result<(), String>,
) -> Result<(), String> {
    if !cfg.is_object()
        || section.is_empty()
        || (!cfg["secrets"].is_null() && !cfg["secrets"].is_object())
        || (!cfg["secrets"][section].is_null() && !cfg["secrets"][section].is_object())
    {
        return Err("expected a secret source mapping".into());
    }
    let mut next = cfg.clone();
    next["secrets"][section]["enabled"] = Value::Bool(false);
    save(&next)?;
    *cfg = next;
    Ok(())
}

crate::hermes_cli::config::readers! {
    Cfg {
        secrets,
        enabled,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn safe_prompts_and_failed_save() {
        assert_eq!(console_safe("\x1b[1m"), "\\[1m");
        let mut lines = ["bad", "0", "3", "2"].into_iter().map(String::from);
        assert_eq!(prompt_index(2, false, || lines.next()), Some(2));
        let mut cfg = json!({});
        assert!(disable_secret_source(&mut cfg, "local", |_| Err("denied".into())).is_err());
        assert_eq!(cfg, json!({}));
    }
}
