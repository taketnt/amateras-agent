//! Diagnostic copy for local sign-in failures. Raw error bodies are not displayed.
use super::config_issues::ConfigIssue;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    ExpiredCode,
    AccessDenied,
    InvalidGrant,
    InvalidClient,
    DeviceRejected,
    Cancelled,
    Network,
    Other,
}

pub fn device_flow_error(code: &str) -> Failure {
    match code {
        "expired_token" | "device_code_timeout" | "timeout" => Failure::ExpiredCode,
        "access_denied" => Failure::AccessDenied,
        "invalid_grant" => Failure::InvalidGrant,
        "invalid_client" => Failure::InvalidClient,
        _ => Failure::DeviceRejected,
    }
}

pub fn is_network_error(class: &str) -> bool {
    matches!(
        class,
        "ConnectError"
            | "ConnectTimeout"
            | "ReadTimeout"
            | "PoolTimeout"
            | "WriteTimeout"
            | "TimeoutException"
            | "RemoteProtocolError"
            | "ReadError"
            | "ProxyError"
            | "UnsupportedProtocol"
            | "NetworkError"
            | "ConnectionError"
            | "ConnectionAbortedError"
            | "ConnectionRefusedError"
            | "ConnectionResetError"
            | "BrokenPipeError"
            | "TimeoutError"
    )
}

pub fn is_device_code_expired(code: &str, oauth_code: &str) -> bool {
    matches!(code, "device_code_timeout" | "timeout") || oauth_code == "expired_token"
}

pub fn is_cancelled(class: &str, exit: Option<i32>) -> bool {
    matches!(class, "KeyboardInterrupt" | "EOFError")
        || (class == "SystemExit" && matches!(exit, None | Some(0 | 130)))
}

pub fn classify(class: &str, exit: Option<i32>, code: &str, oauth_code: &str) -> Failure {
    if is_cancelled(class, exit) {
        Failure::Cancelled
    } else if class == "DeviceCodeExpired" || is_device_code_expired(code, oauth_code) {
        Failure::ExpiredCode
    } else if !oauth_code.is_empty() || class == "SignInCopyError" {
        device_flow_error(oauth_code)
    } else if is_network_error(class) {
        Failure::Network
    } else {
        Failure::Other
    }
}

fn lead(error: Failure) -> &'static str {
    match error {
        Failure::ExpiredCode => "The sign-in code expired. Request a new code.",
        Failure::AccessDenied => "Sign-in was declined in the browser.",
        Failure::InvalidGrant => "The sign-in code was rejected. Request a new code.",
        Failure::InvalidClient => {
            "The server did not recognize this client. Check the installed version."
        }
        Failure::DeviceRejected => "The server rejected the sign-in request.",
        Failure::Cancelled => "Sign-in was cancelled.",
        Failure::Network => "The provider could not be reached. Check your connection or proxy.",
        Failure::Other => "Sign-in did not complete.",
    }
}

pub fn sign_in_failure_lines(error: Failure) -> Vec<String> {
    vec![format!(
        "{} Run 'amateras model' to try again.",
        lead(error)
    )]
}

pub fn provider_setup_failure_lines(error: Failure) -> Vec<String> {
    vec![
        format!("Could not finish connecting a provider. {}", lead(error)),
        "Your provider settings were not changed. Run 'amateras model' to try again.".into(),
    ]
}

/// Accept only diagnostics already sanitized by the local configuration validator.
pub fn unknown_provider_hint(issues: &[ConfigIssue]) -> String {
    if issues.is_empty() {
        return String::new();
    }
    let mut lines =
        vec!["Config issue detected. Run 'amateras doctor' for full diagnostics.".to_owned()];
    for issue in issues {
        let severity = if issue.severity == "error" {
            "ERROR"
        } else {
            "WARNING"
        };
        let message = issue.message.lines().next().unwrap_or_default();
        lines.push(format!("  [{severity}] {message}"));
        if let Some(hint) = issue.hint.lines().next().filter(|s| !s.is_empty()) {
            lines.push(format!("    → {hint}"));
        }
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expired_codes_are_not_transport_timeouts() {
        assert_eq!(
            classify("TimeoutError", None, "device_code_timeout", ""),
            Failure::ExpiredCode
        );
        assert_eq!(classify("TimeoutError", None, "", ""), Failure::Network);
        assert_eq!(
            classify("SystemExit", Some(130), "", ""),
            Failure::Cancelled
        );
        assert!(!is_cancelled("SystemExit", Some(1)));
        assert_eq!(sign_in_failure_lines(Failure::Cancelled).len(), 1);
    }

    #[test]
    fn hints_only_include_first_line() {
        let issue = ConfigIssue {
            severity: "error".into(),
            message: "bad setting".into(),
            hint: "fix\nhidden".into(),
        };
        let text = unknown_provider_hint(&[issue]);
        assert!(text.contains("[ERROR] bad setting"));
        assert!(!text.contains("hidden"));
    }
}
