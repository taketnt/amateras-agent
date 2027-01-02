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

const JOURNAL_HINT: &str = r#"journalctl --user -u amateras-gateway --since "5 min ago""#;
const SYSTEMCTL_FAILED_LINES: [&str; 3] = [
    "Could not {verb} the gateway service; systemd reported an error.",
    "See why with `amateras gateway status --deep` or `{journal}`.",
    "To reinstall the service run `amateras gateway install --force`.",
];
const NO_SYSTEMCTL_LINES: [&str; 2] = [
    "This system has no systemd, so Amateras cannot install a background service here.",
    "Run the gateway directly with `amateras gateway run` (keep it alive with tmux or screen).",
];

/// The exceptions upstream tells apart; `Exit` carries a failed command and its error text.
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
        Failure::Unavailable(_) => Some(NO_SYSTEMCTL_LINES.map(String::from).to_vec()),
        Failure::Exit {
            command,
            public_detail,
        } => {
            let verb = verb_for(command);
            let mut lines: Vec<String> = SYSTEMCTL_FAILED_LINES
                .iter()
                .map(|line| {
                    line.replace("{verb}", verb)
                        .replace("{journal}", JOURNAL_HINT)
                })
                .collect();
            lines.push(format!("Details: {public_detail}"));
            Some(lines)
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
        let lines = explain_service_failure(Failure::Exit {
            command: &["x"],
            public_detail: "d",
        })
        .unwrap();
        assert_eq!(
            lines[1],
            format!("See why with `amateras gateway status --deep` or `{JOURNAL_HINT}`.")
        );
        assert_eq!(
            lines[0],
            "Could not start the gateway service; systemd reported an error."
        );
    }
}
