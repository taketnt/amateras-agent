//! Consent display. Presentation strings are never a command line for execution.
use crate::tools::mcp::policy::is_secret_argument_name;
use serde_json::{json, Value};

fn hidden(c: char) -> bool {
    c.is_control()
        || matches!(c as u32,0xad|0x300..=0x36f|0x61c|0x180b..=0x180f|0x2000..=0x200f|0x2028..=0x202f|0x205f..=0x206f|0x3000|0xfe00..=0xfe0f|0xfeff|0xe0000..=0xe0fff)
}
fn visible(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if hidden(c) {
            let n = c as u32;
            out.push_str(&if n <= 0xffff {
                format!("\\u{n:04x}")
            } else {
                format!("\\U{n:08x}")
            })
        } else {
            out.push(c)
        }
    }
    out
}
pub fn scrub(s: &str) -> String {
    let Some((scheme, rest)) = s.split_once("://") else {
        return visible(s);
    };
    let base = rest.split(['?', '#']).next().unwrap_or_default();
    let host_end = base.find('/').unwrap_or(base.len());
    let host = base[..host_end].rsplit('@').next().unwrap_or_default();
    let mut out = format!("{scheme}://{host}");
    for segment in base[host_end..].split('/').skip(1) {
        out.push('/');
        out.push_str(
            if segment.len() >= 32 || segment.contains(['%', '@', '=']) {
                "***"
            } else {
                segment
            },
        );
    }
    if base != rest {
        out.push_str("?***")
    }
    visible(&out)
}
fn word(s: &str) -> String {
    let text = scrub(s);
    if !text.is_empty()
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_@%+=:,./-".contains(&b))
    {
        return text;
    }
    format!("'{}'", text.replace('\'', "'\"'\"'"))
}
pub fn launch_target(cfg: &Value) -> Option<Value> {
    if let Some(url) = cfg["url"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
        if !url.starts_with("https://") && !url.starts_with("http://") {
            return None;
        }
        return Some(json!({"kind":"remote","target":scrub(url)}));
    }
    let command = cfg["command"].as_str().filter(|s| !s.trim().is_empty())?;
    let mut words = vec![word(command)];
    let args = match &cfg["args"] {
        Value::Null => &[][..],
        Value::String(_) => std::slice::from_ref(&cfg["args"]),
        Value::Array(a) => a.as_slice(),
        _ => return None,
    };
    let mut redact = false;
    for arg in args {
        let arg = arg.as_str()?;
        if redact {
            words.push("***".into());
            redact = false;
            continue;
        }
        let key = arg
            .split(['=', ':'])
            .next()
            .unwrap_or_default()
            .trim_start_matches('-');
        let sensitive = is_secret_argument_name(key)
            || matches!(
                key.to_ascii_lowercase().as_str(),
                "h" | "header"
                    | "u"
                    | "user"
                    | "authorization"
                    | "bearer"
                    | "cookie"
                    | "password"
                    | "key"
                    | "token"
            );
        if sensitive {
            if arg.contains(['=', ':']) {
                words.push("***".into())
            } else {
                words.push(word(arg));
                redact = true
            }
        } else {
            words.push(word(arg))
        }
    }
    let mut out = json!({"kind":"stdio","target":words.join(" ")});
    if let Some(env) = cfg["env"].as_object() {
        let mut keys = env
            .keys()
            .filter(|k| !k.trim().is_empty())
            .map(|k| visible(k))
            .collect::<Vec<_>>();
        keys.sort();
        if !keys.is_empty() {
            out["env"] = json!(keys)
        }
    }
    if let Some(cwd) = cfg["cwd"].as_str().filter(|s| !s.trim().is_empty()) {
        out["cwd"] = word(cwd).into()
    }
    Some(out)
}
pub fn launch_for(servers: &Value, name: &str) -> Option<Value> {
    launch_target(servers.get(name)?)
}
#[test]
fn no_secret_fields() {
    let target=launch_target(&json!({"command":"service","args":["--token","sample","spaced arg"],"env":{"KEY":"sample"}})).unwrap();
    assert!(!target.to_string().contains("sample"));
    assert_eq!(
        scrub("https://user:pw@host/path?token=sample"),
        "https://host/path?***"
    );
}

crate::hermes_cli::config::readers! {
    Cfg {
        url,
        command,
        args,
        env,
        cwd,
    }
}

pub fn matches_wrappers(value: &str) -> bool {
    matches!(
        value,
        "env"
            | "sudo"
            | "doas"
            | "nohup"
            | "setsid"
            | "nice"
            | "ionice"
            | "time"
            | "timeout"
            | "stdbuf"
            | "command"
            | "exec"
            | "busybox"
            | "chroot"
            | "xargs"
            | "uv"
            | "uvx"
            | "npx"
            | "pnpm"
            | "bunx"
            | "pipx"
            | "poetry"
            | "yarn"
    )
}

crate::native::patterns::compiled!(LONG_FLAG_PATTERN, r#"\A(?:--([^=:]+)([=:]?))"#);

crate::native::patterns::compiled!(URL_PATTERN, r#"\b[A-Za-z][A-Za-z0-9+.-]*://[^\s]+"#);

crate::native::patterns::compiled!(NEEDS_QUOTE_PATTERN, r#"[\s'\"\\;|&$`<>(){}]"#);

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        args,
        command,
        cwd,
        env,
        url,
    }
}

crate::native::inputs::assign! {
    Out {
        set_cwd ["cwd"],
        set_env ["env"],
    }
}
