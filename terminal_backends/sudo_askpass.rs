use super::sudo::sudo_invocations;
use crate::approval::detection::sudo_stdin::sudo_requests_stdin;
pub fn sudo_command_words(command: &str) -> Option<Vec<String>> {
    let mut out = Vec::new();
    for invocation in sudo_invocations(command).ok()? {
        let name = invocation.first()?;
        if name.contains(['$', '`']) {
            return None;
        }
        if !out.contains(name) {
            out.push(name.clone());
        }
    }
    (!out.is_empty()).then_some(out)
}
pub fn has_own_stdin_or_askpass(command: &str) -> bool {
    let Ok(calls) = sudo_invocations(command) else {
        return true;
    };
    calls.iter().any(|v| {
        sudo_requests_stdin(&v[1..]).unwrap_or(true)
            || v.iter()
                .skip(1)
                .take_while(|w| w.starts_with('-') && w.as_str() != "--")
                .any(|w| w == "--askpass" || (!w.starts_with("--") && w.contains('A')))
    })
}

pub fn matches_value_long_options(value: &str) -> bool {
    matches!(
        value,
        "--user"
            | "--group"
            | "--prompt"
            | "--close-from"
            | "--chdir"
            | "--chroot"
            | "--role"
            | "--type"
            | "--other-user"
            | "--command-timeout"
            | "--host"
            | "--login-class"
    )
}

crate::native::patterns::compiled!(REDIRECTION_PATTERN, r#"\A(?:^[0-9]*(?:[<>]|&>))"#);

crate::native::patterns::compiled!(
    BARE_REDIRECTION_PATTERN,
    r#"\A(?:^[0-9]*(?:<<<|<<-?|<>|>>|>\||<|>)$)"#
);

pub const TIMEOUT_SLACK_S: usize = 30;
pub const FALLBACK_TIMEOUT_S: usize = 120;
