//! Session settings are applied by the owner before any CLI mirror changes.
use super::gateway_cli_commands::{Connection, GatewayClientError};
use crate::gateway::session_cron_commands::cron_read;
use serde_json::{json, Value};

pub const GATEWAY_SETTINGS: [&str; 9] = [
    "personality",
    "busy",
    "approvals",
    "footer",
    "fast",
    "refine",
    "review",
    "cron",
    "toolsets",
];

// POSIX shlex.split with comments disabled. Quoted empty arguments matter.
fn words(s: &str) -> Option<Vec<String>> {
    let mut chars = s.chars();
    let mut word = String::new();
    let mut tokens = Vec::new();
    let mut quote = None;
    let mut started = false;
    while let Some(c) = chars.next() {
        if quote == Some(c) {
            quote = None;
        } else if quote.is_none() && matches!(c, '\'' | '"') {
            quote = Some(c);
            started = true;
        } else if c == '\\' && quote != Some('\'') {
            let next = chars.next()?;
            if quote == Some('"') && !matches!(next, '\\' | '"') {
                word.push('\\');
            }
            word.push(next);
            started = true;
        } else if quote.is_none() && matches!(c, ' ' | '\t' | '\r' | '\n') {
            if started {
                tokens.push(std::mem::take(&mut word));
                started = false;
            }
        } else {
            started = true;
            word.push(c);
        }
    }
    if quote.is_some() {
        return None;
    }
    if started {
        tokens.push(word);
    }
    Some(tokens)
}

pub fn unbounded(canonical: &str, arg: &str) -> bool {
    canonical == "cron"
        && words(arg).is_some_and(|parts| {
            let tokens: Vec<_> = parts.iter().map(String::as_str).collect();
            cron_read(&tokens).is_none()
        })
}

pub trait SettingConnection: Connection {
    /// Use an independent, cancellable socket. None means the user stopped waiting.
    fn call_unbounded(&mut self, args: Value) -> Result<Option<Value>, GatewayClientError>;
}

pub trait Client {
    fn session_id(&self) -> &str;
    fn print_line(&mut self, line: &str);
    fn set_busy_input_mode(&mut self, mode: &str);
    fn watch_subagents(&mut self);
}

pub fn run(
    cli: &mut dyn Client,
    connection: Option<&mut dyn SettingConnection>,
    canonical: &str,
    cmd: &str,
) -> bool {
    let Some(connection) = connection.filter(|_| GATEWAY_SETTINGS.contains(&canonical)) else {
        return false;
    };
    let arg = cmd
        .trim()
        .split_once(char::is_whitespace)
        .map_or("", |(_, tail)| tail.trim());
    let command = if arg.is_empty() {
        canonical.to_owned()
    } else {
        format!("{canonical} {arg}")
    };
    let args = json!({"session_id":cli.session_id(),"command":command});
    let result = if unbounded(canonical, arg) {
        connection.call_unbounded(args)
    } else {
        connection.call("slash.exec", args).map(Some)
    };
    let reply = match result {
        Ok(Some(reply)) => reply,
        Ok(None) => return true,
        Err(e) => {
            cli.print_line(&format!("  /{canonical}: {}", e.message));
            return true;
        }
    };
    for line in reply["output"].as_str().unwrap_or_default().lines() {
        if line.is_empty() || canonical == "toolsets" {
            cli.print_line(line);
        } else {
            cli.print_line(&format!("  {line}"));
        }
    }
    match canonical {
        "busy" => {
            let mode = arg.to_ascii_lowercase();
            if matches!(mode.as_str(), "queue" | "steer" | "interrupt") {
                cli.set_busy_input_mode(&mode);
            }
        }
        "review" => cli.watch_subagents(),
        _ => {}
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_complete_cron_writes_wait_without_timeout() {
        assert!(unbounded("cron", "run 'night shift'"));
        assert!(!unbounded("cron", "run 'broken"));
        assert!(!unbounded("cron", "'list' --all"));
        assert!(!unbounded("cron", ""));
        assert!(!unbounded("review", "run"));
    }

    #[derive(Default)]
    struct Fake(String);

    impl Connection for Fake {
        fn call(&mut self, method: &str, args: Value) -> Result<Value, GatewayClientError> {
            assert_eq!(method, "slash.exec");
            assert_eq!(args["command"], "busy STEER");
            if self.0.is_empty() {
                return Err(GatewayClientError {
                    message: "denied".into(),
                    detail: None,
                });
            }
            Ok(json!({"output":"accepted"}))
        }
    }
    impl SettingConnection for Fake {
        fn call_unbounded(&mut self, _: Value) -> Result<Option<Value>, GatewayClientError> {
            panic!("unexpected cron request")
        }
    }
    impl Client for Fake {
        fn session_id(&self) -> &str {
            "s"
        }
        fn print_line(&mut self, _: &str) {}
        fn set_busy_input_mode(&mut self, mode: &str) {
            self.0 = mode.into();
        }
        fn watch_subagents(&mut self) {}
    }

    #[test]
    fn refusal_keeps_local_mode() {
        let mut cli = Fake("queue".into());
        let mut c = Fake::default();
        assert!(run(&mut cli, Some(&mut c), "busy", "/busy STEER"));
        assert_eq!(cli.0, "queue");
        c.0 = "accept".into();
        assert!(run(&mut cli, Some(&mut c), "busy", "/busy STEER"));
        assert_eq!(cli.0, "steer");
    }
}
