//! Local risk classification. A clean scan alone cannot authorize an invocation.
use super::{
    ansi_c, applescript, config_set, deny_projection, fetch_exec, hermes_store, pipe_launchers,
    remote_power, remote_vcs, self_repo_guard, sudo_stdin, variation_selectors, windows_hardline,
    wmic, wrappers,
};
use crate::approval::tool_policy::Decision;
pub fn detect_hardline_command(command: &str) -> Option<&'static str> {
    if !variation_selectors::hidden_variation_selectors(command).is_empty() {
        return Some("hidden variation selectors");
    }
    if sudo_stdin::check_sudo_stdin_guard(command) == Ok(true) {
        return Some("password input is prohibited");
    }
    if let Ok(parts) = wrappers::segments(command) {
        for segment in parts {
            if segment.program() == "rm"
                && segment
                    .args()
                    .iter()
                    .any(|s| matches!(s.as_str(), "/" | "/*" | "~" | "$HOME" | "${HOME}"))
            {
                return Some("protected deletion target");
            }
        }
    }
    None
}
pub fn detect_content_rule_keys(command: &str) -> Vec<&'static str> {
    if command.trim().is_empty() || command.len() > 65536 || command.contains('\0') {
        return vec!["parser_limit"];
    }
    let Ok(expanded) = ansi_c::expand_ansi_c_quotes(command) else {
        return vec!["unresolved_quoting"];
    };
    let Ok(parts) = wrappers::segments(&expanded) else {
        return vec!["unresolved_command"];
    };
    let mut keys = Vec::new();
    for (key, review) in [
        ("policy_change", config_set::requires_review(&expanded)),
        (
            "unresolved_projection",
            deny_projection::requires_review(&expanded),
        ),
        ("protected_store", hermes_store::requires_review(&expanded)),
        ("fetch_exec", fetch_exec::requires_review(&expanded)),
        ("pipe_launcher", pipe_launchers::requires_review(&expanded)),
        ("remote_power", remote_power::requires_review(&expanded)),
        ("remote_vcs", remote_vcs::requires_review(&expanded)),
        ("self_repo", self_repo_guard::requires_review(&expanded)),
        ("sudo_input", sudo_stdin::requires_review(&expanded)),
        ("windows", windows_hardline::requires_review(&expanded)),
        ("wmic", wmic::requires_review(&expanded)),
        ("applescript", applescript::requires_review(&expanded)),
    ] {
        if review {
            keys.push(key);
        }
    }
    if parts.iter().any(|p| {
        matches!(
            p.program().as_str(),
            "rm" | "rmdir"
                | "unlink"
                | "shred"
                | "chmod"
                | "chown"
                | "mkfs"
                | "dd"
                | "shutdown"
                | "reboot"
                | "kill"
                | "killall"
                | "sudo"
                | "su"
        )
    }) {
        keys.push("destructive_or_privileged");
    }
    keys
}
pub fn classify(command: &str) -> Decision {
    if command.len() > 65536
        || command.trim().is_empty()
        || command.contains('\0')
        || detect_hardline_command(command).is_some()
    {
        return Decision::Deny;
    }
    if let Ok(expanded) = ansi_c::expand_ansi_c_quotes(command) {
        if expanded != command && detect_hardline_command(&expanded).is_some() {
            return Decision::Deny;
        }
    }
    if detect_content_rule_keys(command).is_empty() {
        Decision::Allow
    } else {
        Decision::Ask
    }
}

pub fn matches_bash_options_with_arg(value: &str) -> bool {
    matches!(
        value,
        "-O" | "+O" | "-o" | "+o" | "--init-file" | "--rcfile"
    )
}

pub fn matches_shell_names(value: &str) -> bool {
    matches!(value, "bash" | "sh" | "zsh" | "ksh" | "dash")
}

pub fn matches_quote_masked_hardline_descriptions(value: &str) -> bool {
    matches!(value, "redirect to raw block device" | "fork bomb")
}

pub fn matches_shell_command_transitions(value: &str) -> bool {
    matches!(
        value,
        "if" | "then" | "else" | "elif" | "do" | "while" | "until" | "!" | "coproc"
    )
}

pub fn matches_command_wrapper_words(value: &str) -> bool {
    matches!(
        value,
        "sudo"
            | "env"
            | "exec"
            | "nohup"
            | "setsid"
            | "time"
            | "command"
            | "builtin"
            | "nice"
            | "timeout"
            | "stdbuf"
            | "ionice"
            | "chrt"
            | "taskset"
            | "chroot"
    )
}

pub fn matches_shell_carrier_names(value: &str) -> bool {
    matches!(
        value,
        "eval" | "sh" | "bash" | "zsh" | "ksh" | "dash" | "source" | "."
    )
}

pub const MAX_SUBSTITUTION_DEPTH: usize = 32;
pub const MAX_EVAL_NESTING: usize = 8;

crate::native::inputs::selectors! {
    @module membership;
    Chars {
        c ["c"],
    }
}
