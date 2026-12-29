//! Command metadata and rendering only. Rendering never authorizes execution.
use serde_json::Value;
pub const BUILTIN_TTS_PROVIDERS: &[&str] = &[
    "edge",
    "elevenlabs",
    "openai",
    "minimax",
    "xai",
    "mistral",
    "gemini",
    "neutts",
    "kittentts",
    "piper",
    "deepinfra",
];
pub fn shell_quote_context(template: &str, position: usize) -> Option<char> {
    let mut quote = None;
    let mut escaped = false;
    for c in template.chars().take(position) {
        if escaped {
            escaped = false;
            continue;
        }
        if quote != Some('\'') && c == '\\' {
            escaped = true;
            continue;
        }
        if quote == Some(c) {
            quote = None
        } else if quote.is_none() && matches!(c, '\'' | '"') {
            quote = Some(c)
        }
    }
    quote
}
pub fn quote_command_placeholder(
    value: &str,
    quote: Option<char>,
    windows: bool,
) -> Result<String, &'static str> {
    if value.contains('\0') || windows && value.chars().any(|c| "&|^<>%!\"\r\n".contains(c)) {
        return Err("Unsafe command placeholder");
    }
    if quote == Some('\'') {
        return Ok(value.replace('\'', "'\\''"));
    }
    if windows {
        let extra = "\\".repeat(value.len() - value.trim_end_matches('\\').len());
        if quote == Some('"') {
            return Ok(format!("{value}{extra}"));
        }
        return Ok(if value.is_empty() || value.contains([' ', '\t']) {
            format!("\"{value}{extra}\"")
        } else {
            value.into()
        });
    }
    if quote == Some('"') {
        let mut result = String::new();
        for c in value.chars() {
            if matches!(c, '\\' | '"' | '$' | '\x60') {
                result.push('\\')
            }
            result.push(c);
        }
        return Ok(result);
    }
    if !value.is_empty()
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_@%+=:,./-".contains(&c))
    {
        return Ok(value.into());
    }
    Ok(format!("'{}'", value.replace('\'', "'\"'\"'")))
}
pub fn render_command_template(
    template: &str,
    fields: &[(&str, &str)],
    windows: bool,
) -> Result<String, &'static str> {
    if template.contains('\0') {
        return Err("Invalid template");
    }
    let mut rendered = String::new();
    let mut i = 0;
    while i < template.len() {
        let rest = &template[i..];
        let previous = template[..i].chars().next_back();
        if rest.starts_with('{') && previous != Some('$') && (windows || previous != Some('\\')) {
            let mut matched = false;
            for &(name, value) in fields {
                let single = format!("{{{name}}}");
                let double = format!("{{{single}}}");
                let len = if rest.starts_with(&double) {
                    double.len()
                } else if rest.starts_with(&single) {
                    single.len()
                } else {
                    continue;
                };
                let ctx = shell_quote_context(template, template[..i].chars().count());
                rendered.push_str(&quote_command_placeholder(value, ctx, windows)?);
                i += len;
                matched = true;
                break;
            }
            if matched {
                continue;
            }
        }
        let c = rest.chars().next().unwrap();
        rendered.push(c);
        i += if rest.starts_with("{{") || rest.starts_with("}}") {
            2
        } else {
            c.len_utf8()
        };
    }
    Ok(rendered)
}
pub fn resolve_command_config<'a>(
    provider: &str,
    cfg: &'a Value,
    reserved: &[&str],
) -> Option<&'a Value> {
    let key = provider.trim().to_ascii_lowercase();
    if key.is_empty() || reserved.contains(&key.as_str()) {
        return None;
    }
    let section = &cfg["providers"][key.as_str()];
    let section = if section.is_object() {
        section
    } else {
        &cfg[key.as_str()]
    };
    let kind = section["type"].as_str().unwrap_or("").trim();
    ((kind.is_empty() || kind.eq_ignore_ascii_case("command"))
        && !section["command"].as_str()?.trim().is_empty())
    .then_some(section)
}
pub fn command_timeout(cfg: &Value, default: f64) -> f64 {
    let value = cfg.get("timeout").unwrap_or(&cfg["timeout_seconds"]);
    value
        .as_f64()
        .or_else(|| value.as_str()?.trim().parse().ok())
        .filter(|v| v.is_finite() && *v > 0.)
        .unwrap_or(default)
}
pub fn command_output_format(cfg: &Value, formats: &[&str], default: &str) -> String {
    let raw = cfg["format"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| cfg["output_format"].as_str())
        .unwrap_or(default);
    let fmt = raw.trim().trim_start_matches('.').to_ascii_lowercase();
    if formats.contains(&fmt.as_str()) {
        fmt
    } else {
        default.into()
    }
}
#[test]
fn quoted_arguments() {
    assert_eq!(
        render_command_template(
            "test {{file}} \"{name}\"",
            &[("file", "a b"), ("name", "$x")],
            false
        )
        .unwrap(),
        "test 'a b' \"\\$x\""
    );
    assert!(quote_command_placeholder("a&b", None, true).is_err());
}
