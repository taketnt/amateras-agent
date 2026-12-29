//! Render service errors without executing any service-manager commands.
use std::fmt;

#[derive(Debug, Clone, Copy)]
pub struct SystemctlUnavailableError;

impl fmt::Display for SystemctlUnavailableError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("systemctl is not available on this system")
    }
}

impl std::error::Error for SystemctlUnavailableError {}

pub enum Failure<'a> {
    Unavailable(SystemctlUnavailableError),
    Exit {
        command: &'a [&'a str],
        public_detail: &'a str,
    },
    Other,
}

fn verb_for(command: &[&str]) -> &'static str {
    for &arg in command {
        match arg {
            "start" => return "start",
            "restart" => return "restart",
            "stop" => return "stop",
            _ => {}
        }
    }
    "start"
}

pub fn explain_service_failure(error: Failure<'_>) -> Option<Vec<String>> {
    match error {
        Failure::Unavailable(_) => Some(vec![
            "This system has no systemd, so Amateras cannot install a background service here.".into(),
            "Run the gateway directly with `amateras gateway run` (keep it alive with tmux or screen).".into(),
        ]),
        Failure::Exit { command, public_detail } => {
            let verb = verb_for(command);
            let journal = r#"journalctl --user -u amateras-gateway --since "5 min ago""#;
            Some(vec![
                format!("Could not {verb} the gateway service; systemd reported an error."),
                format!("See why with `amateras gateway status --deep` or `{journal}`."),
                "To reinstall the service run `amateras gateway install --force`.".into(),
                format!("Details: {public_detail}"),
            ])
        }
        Failure::Other => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_errors_only() {
        let error = Failure::Exit {
            command: &["systemctl", "--user", "restart", "stop"],
            public_detail: "failed",
        };
        let lines = explain_service_failure(error).unwrap();
        assert!(lines[0].contains("restart"));
        assert_eq!(lines[3], "Details: failed");
        assert_eq!(verb_for(&[]), "start");
        assert!(explain_service_failure(Failure::Other).is_none());
        let unavailable = Failure::Unavailable(SystemctlUnavailableError);
        assert_eq!(explain_service_failure(unavailable).unwrap().len(), 2);
    }
}
