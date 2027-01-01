//! Local plugin isolation policy. Launcher selection never runs a command.
use serde_json::Value;
use std::path::Path;

pub const HOST_PROCESS_ENV: &str = "AMATERAS_PLUGIN_HOST_PROCESS";
pub const ISOLATION_IN_PROCESS: &str = "in_process";
pub const ISOLATION_HOST: &str = "host";

pub fn isolation_mode(config: &Value, in_host: bool) -> &'static str {
    if in_host {
        return ISOLATION_IN_PROCESS;
    }
    match config["plugins"]["isolation"]
        .as_str()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
        .replace('-', "_")
        .as_str()
    {
        "host" => ISOLATION_HOST,
        _ => ISOLATION_IN_PROCESS,
    }
}

fn split_launcher(text: &str) -> Result<Vec<String>, &'static str> {
    let mut argv = vec![];
    let mut word = String::new();
    let mut quote = None;
    let mut started = false;
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match (c, quote) {
            ('\\', q) if q != Some('\'') => {
                let next = chars.next().ok_or("trailing launcher escape")?;
                if q == Some('"') && !matches!(next, '\\' | '"') {
                    word.push('\\');
                }
                word.push(next);
            }
            (ch, Some(q)) if ch == q => quote = None,
            ('\'' | '"', None) => quote = Some(c),
            (ch, None) if ch.is_whitespace() => {
                if started {
                    argv.push(std::mem::take(&mut word));
                }
                started = false;
                continue;
            }
            _ => word.push(c),
        }
        started = true;
    }
    if quote.is_some() {
        return Err("unclosed launcher quote");
    }
    if started {
        argv.push(word);
    }
    Ok(argv)
}

pub fn host_launcher(config: &Value) -> Result<Vec<String>, &'static str> {
    let args = match &config["plugins"]["host"]["launcher"] {
        Value::Null => vec![],
        Value::String(s) => split_launcher(s)?,
        Value::Array(a) => a
            .iter()
            .map(|v| {
                v.as_str()
                    .map(String::from)
                    .ok_or("invalid launcher argument")
            })
            .collect::<Result<Vec<_>, _>>()?,
        _ => return Err("invalid launcher"),
    };
    if args.first().is_some_and(|s| s.trim().is_empty())
        || args.iter().any(|s| s.contains(['\0', '\r', '\n']))
    {
        return Err("invalid launcher argument");
    }
    Ok(args)
}

pub fn home_moved_refusal(opened: &Path, current: &Path) -> Option<&'static str> {
    (!opened.is_absolute() || opened != current).then_some("plugin home changed; restart Amateras")
}

/// Paths must be resolved by the host against the original profile binding.
pub fn launcher_for(
    opened: &Path,
    current: &Path,
    config: &Value,
    managed: &Value,
    managed_only: bool,
) -> Result<Vec<String>, &'static str> {
    if let Some(e) = home_moved_refusal(opened, current) {
        return Err(e);
    }
    if managed_only || managed["plugins"]["host"].get("launcher").is_some() {
        host_launcher(managed)
    } else {
        host_launcher(config)
    }
}

pub fn in_process_import_refusal(
    what: &str,
    bundled: bool,
    config: &Value,
    in_host: bool,
) -> Option<String> {
    (!bundled && isolation_mode(config, in_host) == ISOLATION_HOST).then(|| {
        format!("{what} requires in-process loading; the plugin host is required by policy")
    })
}

pub fn unsupported_method(name: &str) -> bool {
    matches!(
        name,
        "register_login_backend"
            | "register_browser_page_backend"
            | "register_platform"
            | "register_platform_handler"
            | "register_slack_action_handler"
            | "register_dashboard_auth_provider"
            | "register_approval_transport"
            | "post_message"
            | "apost_message"
            | "fork_session"
            | "post_card"
            | "apost_card"
    )
}

crate::hermes_cli::config::readers! {
    Config {
        plugins,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Host {
        launcher ["launcher"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        plugins,
    }
    Host {
        launcher,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn host_policy_and_launcher_arguments() {
        let c = json!({"plugins":{"isolation":"HOST","host":{"launcher":"host 'a b' \"\""}}});
        assert_eq!(host_launcher(&c).unwrap(), ["host", "a b", ""]);
        assert!(in_process_import_refusal("tool", false, &c, false).is_some());
        assert!(in_process_import_refusal("tool", true, &c, false).is_none());
        assert_eq!(isolation_mode(&c, true), ISOLATION_IN_PROCESS);
        assert!(split_launcher("unclosed '").is_err());
    }
}
