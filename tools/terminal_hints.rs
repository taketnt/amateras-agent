//! Bounded diagnostics. Do not quote commands, file names or other user data in hints.
const WINDOW: usize = 8192;
fn head(s: &str) -> &str {
    let mut i = s.len().min(WINDOW);
    while !s.is_char_boundary(i) {
        i -= 1
    }
    &s[..i]
}
fn tail(s: &str) -> &str {
    let mut i = s.len().saturating_sub(WINDOW);
    while !s.is_char_boundary(i) {
        i += 1
    }
    &s[i..]
}
fn first_token(command: &str) -> &str {
    command
        .split_whitespace()
        .find(|word| {
            !word.split_once('=').is_some_and(|(k, _)| {
                !k.is_empty() && k.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
            })
        })
        .and_then(|s| s.rsplit('/').next())
        .unwrap_or("")
}
pub fn annotate_failure(code: i32, output: &str) -> Option<&'static str> {
    if code == 0 {
        return None;
    }
    let text = head(output);
    if code == 126
        && tail(output)
            .trim_end()
            .lines()
            .next_back()
            .is_some_and(|s| {
                s.contains("cd:") && (s.contains("No such file") || s.contains("Permission denied"))
            })
    {
        return Some("Check the working directory and its permissions before retrying.");
    }
    if text.lines().any(|s| {
        s.starts_with("CONFLICT ")
            || s.contains("Automatic merge failed")
            || s.ends_with("needs merge")
    }) {
        return Some("Inspect unresolved files and resolve the merge before retrying.");
    }
    for (pattern, note) in [
        (
            "Unknown JSON field:",
            "Use a field listed by the installed CLI version.",
        ),
        (
            "command not found",
            "Check the executable name and PATH in this environment.",
        ),
        (
            "No module named",
            "Check the selected environment and its installed modules.",
        ),
        (
            "No space left on device",
            "Check free space and quota on the execution host.",
        ),
        (
            "Address already in use",
            "Check the listener or choose a free port.",
        ),
        (
            "Permission denied",
            "Check access to the target in this session.",
        ),
        (
            "No such file or directory",
            "Check the path and the working directory on the execution host.",
        ),
        (
            "not a git repository",
            "Check the working directory and repository root.",
        ),
    ] {
        if text.contains(pattern) {
            return Some(note);
        }
    }
    match code {
        126 => Some("Check executable permissions and format."),
        127 => Some("Check the command name and PATH on the execution host."),
        137 | -9 => Some("Check memory limits and termination events."),
        _ => None,
    }
}
pub fn annotate_masked_success(command: &str, output: &str) -> Option<&'static str> {
    if matches!(
        first_token(command),
        "grep"
            | "rg"
            | "ag"
            | "find"
            | "ls"
            | "cat"
            | "head"
            | "tail"
            | "jq"
            | "awk"
            | "sed"
            | "strings"
            | "zcat"
            | "journalctl"
            | "dmesg"
            | "echo"
            | "printf"
    ) {
        return None;
    }
    let fallback = command
        .split("||")
        .skip(1)
        .any(|part| matches!(first_token(part), "echo" | "printf" | "true" | ":"));
    let pipe = command.split('|').skip(1).any(|part| {
        matches!(
            first_token(part),
            "head" | "tail" | "tee" | "grep" | "sed" | "awk"
        )
    });
    if !fallback && !pipe {
        return None;
    }
    let failure = |s: &str| {
        [
            "error[E",
            "error: could not compile",
            "error: aborting due to",
            "Traceback (most recent call last)",
            "compilation terminated.",
            "test result: FAILED",
        ]
        .iter()
        .any(|p| s.contains(p))
            || s.lines().any(|l| {
                l.trim_start_matches(['=', ' '])
                    .split_once(' ')
                    .is_some_and(|(n, rest)| {
                        n.parse::<u32>().is_ok_and(|n| n > 0) && rest.starts_with("failed")
                    })
            })
    };
    if !failure(head(output)) && !failure(tail(output)) {
        return None;
    }
    Some(if fallback {
        "A fallback may have hidden a failure. Check the original command's exit status."
    } else {
        "A pipeline may have hidden a failure. Check each stage's exit status."
    })
}

crate::native::patterns::compiled!(
    WRAPPER_CD_FAILURE_PATTERN,
    r#"\A(?:(?:[A-Za-z]:)?[^:\n]*: (?:[^:\n]+ \d+ ?: )?cd: (.+): ([^:\n]+))\z"#
);

pub const SCAN_CHARS: usize = 4000;
