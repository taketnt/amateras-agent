//! Reload only the explicitly selected source. MCP confirmation belongs to the host.
pub trait ReloadHost {
    fn reload_env(&mut self) -> Result<usize, String>;
    fn env_reloaded(&self, count: usize) -> String;
    fn confirm_and_reload_mcp(&mut self, command: &str) -> Result<String, String>;
    fn reload_skills(&mut self, command: &str) -> Result<String, String>;
    fn usage(&self) -> &str;
}

pub fn run_reload_command(host: &mut dyn ReloadHost, cmd: &str) -> Result<String, String> {
    let mut words = super::input_sanitize::words(cmd).skip(1);
    let Some(sub) = words.next() else {
        let count = host.reload_env()?;
        return Ok(format!("  {}", host.env_reloaded(count)));
    };
    let sub = sub.to_lowercase();
    let mut line = format!("/reload {sub}");
    for arg in words {
        line.push(' ');
        line.push_str(arg);
    }
    match sub.as_str() {
        "mcp" => host.confirm_and_reload_mcp(&line),
        "skills" => host.reload_skills(&line),
        _ => Ok(super::input_sanitize::logical_lines(host.usage())
            .map(|s| format!("  {s}"))
            .collect::<Vec<_>>()
            .join("\n")),
    }
}

pub fn lookup_subcommands(key: &str) -> Option<&'static str> {
    match key {
        "mcp" => Some("_confirm_and_reload_mcp"),
        "skills" => Some("_cmd_reload_skills"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Host;
    impl ReloadHost for Host {
        fn reload_env(&mut self) -> Result<usize, String> {
            Ok(2)
        }
        fn env_reloaded(&self, count: usize) -> String {
            format!("{count} values")
        }
        fn confirm_and_reload_mcp(&mut self, command: &str) -> Result<String, String> {
            Err(format!("refused {command}"))
        }
        fn reload_skills(&mut self, command: &str) -> Result<String, String> {
            Ok(command.to_owned())
        }
        fn usage(&self) -> &str {
            "mcp\rskills\u{2028}"
        }
    }

    #[test]
    fn normalized_subcommands_and_no_fallback_on_refusal() {
        let run = |s: &str| run_reload_command(&mut Host, s);
        assert_eq!(run("/reload\u{1e}skills").unwrap(), "/reload skills");
        assert_eq!(run("/reload").unwrap(), "  2 values");
        assert_eq!(run("/reload Foo").unwrap(), "  mcp\n  skills");
        assert_eq!(run("/reload SkILLS  A B").unwrap(), "/reload skills A B");
        assert_eq!(run("/reload MCP\tX").unwrap_err(), "refused /reload mcp X");
    }
}
