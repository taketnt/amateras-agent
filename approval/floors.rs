//! Conservative command admission checks. Invalid policies and ambiguous
//! shell syntax never grant a permanent exception.
use serde_json::{json, Value};
pub const POLICY_UNVERIFIED: &str = "approvals.deny is unavailable or invalid";
pub const PARSER_LIMIT: &str = "command exceeds the safe policy parser budget";
const MAX: usize = 65536;
pub(crate) fn glob(pattern: &str, text: &str) -> bool {
    if pattern.len() > 512 || text.len() > MAX || pattern.contains(['[', ']']) {
        return false;
    }
    let p: Vec<_> = pattern.chars().collect();
    let t: Vec<_> = text.chars().collect();
    let (mut i, mut j, mut star, mut back) = (0, 0, None, 0);
    while j < t.len() {
        if p.get(i) == Some(&'*') {
            star = Some(i);
            i += 1;
            back = j;
        } else if p.get(i).is_some_and(|c| *c == '?' || *c == t[j]) {
            i += 1;
            j += 1;
        } else if let Some(k) = star {
            back += 1;
            j = back;
            i = k + 1;
        } else {
            return false;
        }
    }
    p[i..].iter().all(|c| *c == '*')
}
pub fn has_allowlist_shell_operator(command: &str) -> bool {
    if command.trim().is_empty() || command.len() > MAX {
        return true;
    }
    let mut quote = None;
    for c in command.chars() {
        if c.is_control() || ";&|<>$\x60(){}[]\\!".contains(c) {
            return true;
        }
        if matches!(c, '\'' | '"') {
            if quote == Some(c) {
                quote = None;
            } else if quote.is_none() {
                quote = Some(c)
            }
        }
    }
    let first = command.split_whitespace().next().unwrap_or("");
    quote.is_some()
        || first.contains(['=', '\'', '"'])
        || matches!(
            first.rsplit('/').next(),
            Some(
                "eval"
                    | "exec"
                    | "source"
                    | "."
                    | "sh"
                    | "bash"
                    | "zsh"
                    | "fish"
                    | "dash"
                    | "env"
                    | "command"
                    | "builtin"
                    | "time"
                    | "xargs"
                    | "sudo"
            )
        )
}
pub fn matching_permanent_allowlist_entry<'a>(
    command: &str,
    rules: impl IntoIterator<Item = &'a str>,
) -> Option<&'a str> {
    if has_allowlist_shell_operator(command) {
        return None;
    }
    let command = command.trim();
    rules.into_iter().map(str::trim).find(|rule| {
        if rule.is_empty() || rule.len() > 512 {
            return false;
        }
        command == *rule
            || (rule.contains(['*', '?']) && !rule.starts_with(['*', '?']) && glob(rule, command))
    })
}
pub fn match_user_deny_rule(command: &str, approvals: &Value) -> Option<String> {
    if !approvals.is_object() {
        return Some(POLICY_UNVERIFIED.into());
    }
    let raw = approvals.get("deny")?;
    let Some(patterns) = raw.as_array() else {
        return Some(POLICY_UNVERIFIED.into());
    };
    if patterns.is_empty() {
        return None;
    }
    if patterns.len() > 256 || command.len() > MAX || command.trim().is_empty() {
        return Some(PARSER_LIMIT.into());
    }
    let plain = command.trim().to_lowercase();
    let normalized = plain
        .replace(['\'', '"'], "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let stripped = normalized
        .split_once(' ')
        .map(|(cmd, rest)| format!("{} {rest}", cmd.rsplit('/').next().unwrap_or("")))
        .unwrap_or_else(|| normalized.rsplit('/').next().unwrap_or("").into());
    let mut budget = 4_000_000usize;
    for pattern in patterns {
        let Some(pattern) = pattern
            .as_str()
            .map(str::trim)
            .filter(|p| !p.is_empty() && p.len() <= 512 && !p.contains(['[', ']', '\\']))
        else {
            return Some(POLICY_UNVERIFIED.into());
        };
        let lower = pattern.to_lowercase();
        if lower.len() > 512 || plain.len() > MAX {
            return Some(PARSER_LIMIT.into());
        }
        budget = budget.saturating_sub(plain.len().saturating_mul(lower.len()));
        if budget == 0 {
            return Some(PARSER_LIMIT.into());
        }
        if [&plain, &normalized, &stripped]
            .iter()
            .any(|s| glob(&lower, s))
        {
            return Some(pattern.into());
        }
    }
    if has_allowlist_shell_operator(command) || command.contains(['\'', '"', '*', '?', '~', '#']) {
        return Some(POLICY_UNVERIFIED.into());
    }
    None
}
pub fn user_deny_block_result(pattern: &str) -> Value {
    json!({"approved":false,"user_deny":true,"message":format!("Blocked by command policy ({pattern}). Do not retry.")})
}
pub fn hardline_block_result(description: &str) -> Value {
    json!({"approved":false,"hardline":true,"message":format!("Blocked unconditionally: {description}. Do not retry.")})
}
pub fn sudo_stdin_block_result() -> Value {
    hardline_block_result("Passwords must not be supplied through sudo standard input")
}
pub fn check_command(command: &str, approvals: &Value) -> Result<(), &'static str> {
    if command.trim().is_empty() || command.len() > MAX || command.contains('\0') {
        return Err(PARSER_LIMIT);
    }
    if match_user_deny_rule(command, approvals).is_some() {
        return Err("command denied or policy could not be verified");
    }
    let plain = command.replace(['\'', '"', '\\'], "");
    let words: Vec<_> = plain.split_whitespace().collect();
    if words.iter().any(|w| w.rsplit('/').next() == Some("sudo"))
        && words
            .iter()
            .any(|w| *w == "--stdin" || (w.starts_with('-') && w.contains('S')))
    {
        return Err("sudo stdin is prohibited");
    }
    Ok(())
}

pub fn matches_prefix_words(value: &str) -> bool {
    matches!(value, "builtin" | "command" | "time" | "!")
}

crate::native::inputs::fields! {
    @module option_inputs;
    Approvals {
        deny || [],
    }
}
