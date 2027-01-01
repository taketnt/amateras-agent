//! Human-readable explanations only. These values are never authorization tokens.
use serde_json::{json, Value};
fn scope_text(scope: &str) -> Option<&'static str> {
    match scope {
        "allowlist" => Some("the configured command allowlist"),
        "permanent" => Some("an earlier permanent approval"),
        "session" => Some("an earlier approval in this session"),
        _ => None,
    }
}
pub fn preapproved_result(
    findings: &[(String, String)],
    scope_of: impl Fn(&str) -> Option<String>,
) -> Value {
    let mut entries = vec![];
    for (key, desc) in findings {
        let Some(scope) = scope_of(key).filter(|v| scope_text(v).is_some()) else {
            return json!({"approved":false});
        };
        entries.push(json!({"description":desc,"scope":scope}));
    }
    json!({"approved":!entries.is_empty(),"message":null,"pre_approved":entries})
}
pub fn allowlisted_result(command: &str, rule: &str, description: &str) -> Value {
    if super::floors::matching_permanent_allowlist_entry(command, [rule]).is_none() {
        return json!({"approved":false});
    }
    json!({"approved":true,"message":null,"pre_approved":[{"description":description,"scope":"allowlist","rule":rule}]})
}
pub fn preapproval_note(entries: &[Value]) -> String {
    let mut reasons = vec![];
    for e in entries {
        let Some(scope) = e["scope"].as_str().and_then(scope_text) else {
            return String::new();
        };
        let desc = e["description"].as_str().unwrap_or_default();
        let label = format!("{desc} ({scope})");
        if !reasons.contains(&label) {
            reasons.push(label);
        }
    }
    if reasons.is_empty() {
        String::new()
    } else {
        format!("Command auto-approved by {}.", reasons.join("; "))
    }
}
fn program(cmd: &str) -> &str {
    cmd.split_whitespace()
        .find(|w| {
            !w.split_once('=').is_some_and(|(k, _)| {
                !k.is_empty() && k.chars().all(|c| c.is_alphanumeric() || c == '_')
            })
        })
        .unwrap_or("")
        .rsplit('/')
        .next()
        .unwrap_or("")
}
fn displayable(rule: &str) -> Option<String> {
    let parts: Vec<_> = rule.split(' ').collect();
    match parts.as_slice() {
        ["git", "status" | "diff" | "log" | "fetch" | "push" | "pull" | "add" | "commit" | "show"
        | "branch" | "checkout"] => Some(rule.into()),
        ["chmod", mode, path]
            if (3..=4).contains(&mode.len())
                && mode.bytes().all(|v| matches!(v, b'0'..=b'7'))
                && !path.is_empty()
                && path
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "_.*?/-".contains(c)) =>
        {
            Some(format!("chmod {mode} …"))
        }
        _ => None,
    }
}
pub fn nearest_saved_rule<'a>(
    command: &str,
    rules: impl IntoIterator<Item = &'a str>,
) -> Option<&'a str> {
    let cmd = program(command);
    if cmd.is_empty() {
        return None;
    }
    rules
        .into_iter()
        .map(str::trim)
        .filter(|r| r.len() <= 512 && program(r) == cmd && displayable(r).is_some())
        .min_by_key(|r| {
            let lead = command
                .split_whitespace()
                .zip(r.split_whitespace())
                .take_while(|(w, p)| super::floors::glob(p, w))
                .count();
            let common = command
                .chars()
                .take(512)
                .zip(r.chars())
                .take_while(|(a, b)| a == b)
                .count();
            (std::cmp::Reverse((lead, common)), r.to_string())
        })
}
pub fn prompt_reason(
    layer: &str,
    pending: &str,
    covered: &[(String, String)],
    near_rule: Option<&str>,
    chained: bool,
) -> String {
    let mut out = format!("Approval required ({layer}). {pending}");
    for (desc, scope) in covered {
        if let Some(s) = scope_text(scope) {
            out.push_str(&format!(" Covered by {s} ({desc})."));
        }
    }
    if let Some(rule) = near_rule.and_then(displayable) {
        out.push_str(&format!(
            " Saved rule {rule} does not cover {}.",
            if chained {
                "a chained command"
            } else {
                "this command"
            }
        ));
    }
    out
}

pub fn lookup_scope_phrases(key: &str) -> Option<&'static str> {
    match key {
        "allowlist" => Some("the command_allowlist entry `{rule}` in config.yaml"),
        "permanent" => Some("an 'always' approval the user saved earlier"),
        "session" => Some("an approval the user gave earlier in this session"),
        _ => None,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        rule => "",
    }
}

crate::native::inputs::required! {
    Entry {
        description,
        scope,
    }
}
