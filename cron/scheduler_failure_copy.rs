//! Operator notices never copy arbitrary script output to delivery channels.
const SOURCE_FAILURE_PREFIXES: &[&str] = &[
    "script exited with code",
    "script execution failed",
    "script not found",
    "script path is not a file",
    "script cancelled",
    "blocked: script path",
    "interpreter must be ",
    "interpreter not found:",
    "interpreter path is not a file:",
    "interpreter is not executable:",
    "unable to resolve interpreter path",
    "cannot run .sh/.bash script",
    "monitor_url fetch failed",
    "monitor_url must be http(s):",
    "monitor_url blocked:",
    "monitor_url redirect without a location header",
    "monitor_url exceeded ",
    "monitor job has neither",
];
fn action_template(reason: &str) -> &'static str {
    match reason{
"billing"=>"Top up or wait for the limit to reset, or pin another provider with `amateras cron edit {job_id} --provider <name>`.",
"auth"=>"Sign in again with /login (or `{relogin}` in a terminal), or pin a working provider with `amateras cron edit {job_id} --provider <name>`, then `amateras cron run {job_id}` to retry.",
"model_not_found"=>"Pick another model with `amateras cron edit {job_id} --model <name>`.",
"upstream_blocked"=>"A firewall in front of the provider blocked the request (not your key): set a User-Agent via `extra_headers` on the provider's custom_providers entry, or pin another provider with `amateras cron edit {job_id} --provider <name>`.",
"context_overflow"=>"Shorten the job's prompt with `amateras cron edit {job_id} --prompt <text>`.",
"auth_permanent"=>"Sign in again with /login (or `{relogin}` in a terminal), or pin a working provider with `amateras cron edit {job_id} --provider <name>`, then `amateras cron run {job_id}` to retry.",
"billing_unverified"=>"Top up or wait for the limit to reset, or pin another provider with `amateras cron edit {job_id} --provider <name>`.",
"payload_too_large"=>"Shorten the job's prompt with `amateras cron edit {job_id} --prompt <text>`.",
"content_policy_blocked"=>"Reword the job's prompt with `amateras cron edit {job_id} --prompt <text>`, or pick another model with `amateras cron edit {job_id} --model <name>`.",
"provider_policy_blocked"=>"Retrying won't help: check the account's status and data/privacy settings with the provider, or pin another model with `amateras cron edit {job_id} --model <name>`.",
"region_blocked"=>"Retrying won't help from here: pin a provider or model that serves this region with `amateras cron edit {job_id} --provider <name>` and `--model <name>`.",
"reasoning_configuration"=>"Retrying won't help: set a reasoning effort this model allows (the `reasoning_effort` setting), or pin another model with `amateras cron edit {job_id} --model <name>`.",
"guardrail_blocked"=>"The provider's guardrail blocked this job. Review its prompt and tool output before retrying.",
_=>"Run it again with `amateras cron run {job_id}`, or edit it with `amateras cron edit {job_id}`.",}
}
pub fn cron_output_dir_display(job_id: &str) -> String {
    let home = std::env::var("AMATERAS_HOME")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "~/.amateras".into());
    format!("{}/cron/output/{job_id}/", home.trim_end_matches('/'))
}

fn word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}
fn http_status(text: &str) -> Option<u16> {
    let lower = text.to_ascii_lowercase();
    for (i, c) in lower.char_indices() {
        if !matches!(c, 'h' | 's' | 'e') || lower[..i].chars().next_back().is_some_and(word) {
            continue;
        }
        for prefix in ["http", "error code", "status code", "status"] {
            let Some(tail) = lower[i..].strip_prefix(prefix) else {
                continue;
            };
            let punctuation = tail.chars().take_while(|&c| !word(c)).take(4).count();
            if !(1..=3).contains(&punctuation) {
                continue;
            }
            let digits = tail.trim_start_matches(|c| !word(c));
            let Some(token) = digits.get(..3) else {
                continue;
            };
            if digits[3..].chars().next().is_some_and(word) {
                continue;
            }
            if let Ok(status @ 400..=599) = token.parse() {
                return Some(status);
            }
        }
    }
    None
}
pub fn classify_cron_failure_reason(
    text: &str,
    classify: impl FnOnce(&str, Option<&str>, Option<u16>) -> String,
) -> String {
    let kind = text.split_once(':').and_then(|(prefix, _)| {
        let prefix = prefix.trim_end();
        if !prefix.chars().all(|c| word(c) || c == '.') {
            return None;
        }
        let name = prefix.rsplit('.').next()?;
        (name.starts_with(|c: char| c.is_ascii_uppercase())
            && ["Error", "Timeout", "Exception"]
                .iter()
                .any(|suffix| name.len() > suffix.len() && name.ends_with(suffix)))
        .then_some(name)
    });
    classify(text, kind, http_status(text))
}

/// Provider-specific language comes from the application's error classifier.
pub struct ProviderAdvice<'a> {
    pub cause: Option<&'a str>,
    pub backup_provider_phrase: &'a str,
    pub relogin: &'a str,
    pub discontinued_remedy: Option<&'a str>,
}
pub fn provider_failure_notice(
    job_name: &str,
    job_id: &str,
    reason: &str,
    advice: ProviderAdvice<'_>,
) -> Option<String> {
    let cause = advice.cause?;
    let action = if matches!(
        reason,
        "timeout" | "rate_limit" | "upstream_rate_limit" | "overloaded" | "server_error"
    ) {
        format!("{} It will run again at its next scheduled time. Use `amateras cron run {job_id}` to try now.",advice.backup_provider_phrase)
    } else if let Some(remedy) = advice
        .discontinued_remedy
        .filter(|_| matches!(reason, "auth" | "auth_permanent"))
    {
        format!("{remedy} Change a pinned provider with `amateras cron edit {job_id} --provider <name>`, then retry with `amateras cron run {job_id}`.")
    } else {
        action_template(reason)
            .replace("{job_id}", job_id)
            .replace("{relogin}", advice.relogin)
    };
    Some(format!(
        "⚠️ Cron '{job_name}' failed. {cause}. {action} See `amateras cron runs {job_id}`."
    ))
}
pub fn generic_failure_notice(name: &str, id: &str, cleaned_error: &str) -> String {
    format!("⚠️ Cron '{name}' failed. {cleaned_error}. Check `amateras cron runs {id}` or {}. Retry with `amateras cron run {id}`, edit with `amateras cron edit {id}`, or pause with `amateras cron pause {id}`.",cron_output_dir_display(id))
}
pub fn delivery_failed_notice(name: &str, id: &str, reason: &str, uncertain: bool) -> String {
    let outcome = if uncertain {
        "its result may not have been delivered"
    } else {
        "delivering its result failed"
    };
    format!("⚠️ Cron '{name}' ran, but {outcome}. {reason}. Output is saved under {}. Check `amateras cron runs {id}` or change the destination with `amateras cron edit {id} --deliver <target>`.",cron_output_dir_display(id))
}
pub fn script_timeout_notice(name: &str, id: &str) -> String {
    format!("⚠️ Cron '{name}' failed. Its script timed out. No model was invoked. Check {} or `amateras cron runs {id}`, then retry with `amateras cron run {id}`.",cron_output_dir_display(id))
}
pub fn inactivity_notice(name: &str, id: &str) -> String {
    format!("⚠️ Cron '{name}' stalled and was stopped. Check {} or `amateras cron runs {id}`, then retry with `amateras cron run {id}`.",cron_output_dir_display(id))
}
fn sentence(s: &str) -> String {
    let s = s.trim_end();
    if s.is_empty() || s.ends_with(['.', '!', '?']) {
        s.to_owned()
    } else {
        format!("{s}.")
    }
}
pub fn script_failed_notice(name: &str, id: &str, detail: &str) -> String {
    let detail = sentence(detail.trim());
    let message = if detail.is_empty() {
        "Its script or monitor source did not finish successfully."
    } else {
        &detail
    };
    format!("⚠️ Cron '{name}' failed. {message} No model was invoked. Output under {} (`amateras cron runs {id}`) may contain credentials. Fix the source and retry with `amateras cron run {id}` or pause with `amateras cron pause {id}`.",cron_output_dir_display(id))
}
fn plain_path(path: &str) -> bool {
    if path.chars().count() > 200 {
        return false;
    }
    let bare = if path.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        && path.as_bytes().get(1) == Some(&b':')
    {
        if !path[2..].contains(['/', '\\']) {
            return false;
        }
        &path[2..]
    } else {
        path
    };
    if !bare.chars().all(|c| word(c) || ".~+\\/-".contains(c)) {
        return false;
    }
    let filename = bare.rsplit(['/', '\\']).next().unwrap_or_default();
    if filename.contains('~') {
        return false;
    }
    if let Some((stem, "sh" | "py" | "bash")) = filename.rsplit_once('.') {
        return !stem.is_empty();
    }
    let Some(version) = filename.strip_prefix("python") else {
        return false;
    };
    let version = version.strip_prefix('w').unwrap_or(version);
    let version = version.strip_suffix(".exe").unwrap_or(version);
    version.is_empty()
        || version
            .split('.')
            .all(|part| !part.is_empty() && part.bytes().all(|c| c.is_ascii_digit()))
}
fn vetted_detail(text: &str) -> &str {
    if let Some((label, path)) = text.split_once(": ") {
        if matches!(
            label,
            "Script not found"
                | "Script path is not a file"
                | "Interpreter not found"
                | "Interpreter path is not a file"
                | "Interpreter is not executable"
        ) {
            let path = path.split_once(". Cron scripts ").map_or(path, |(p, _)| p);
            return if plain_path(path) {
                &text[..label.len() + 2 + path.len()]
            } else {
                label
            };
        }
    }
    if matches!(text,"monitor_url redirect without a Location header"|"monitor_url blocked: private/internal or unsafe destination (intranet monitors need security.allow_private_urls: true)")||text.strip_prefix("monitor_url exceeded ").and_then(|s|s.strip_suffix(" redirects")).is_some_and(|s|!s.is_empty()&&s.bytes().all(|c|c.is_ascii_digit())){text}else{""}
}
pub fn script_failure_summary(text: &str) -> &str {
    let detail = vetted_detail(text);
    if !detail.is_empty() {
        return detail;
    }
    let s = text.trim();
    if s.starts_with("Script cancelled") {
        return "Script cancelled";
    }
    for (prefix, suffix) in [
        ("Script exited with code ", ""),
        ("Script timed out after ", "s"),
    ] {
        let Some(rest) = s.strip_prefix(prefix) else {
            continue;
        };
        let digits = if suffix.is_empty() {
            rest.strip_prefix('-').unwrap_or(rest)
        } else {
            rest
        };
        let tail = digits.trim_start_matches(|c: char| c.is_ascii_digit());
        if digits.len() > tail.len() && tail.starts_with(suffix) {
            return &s[..s.len() - tail.len() + suffix.len()];
        }
    }
    "The script did not finish successfully."
}
pub fn source_failure_notice(name: &str, id: &str, text: &str) -> Option<String> {
    let lower = text.to_lowercase();
    if lower.starts_with("script timed out") {
        return Some(script_timeout_notice(name, id));
    }
    SOURCE_FAILURE_PREFIXES
        .iter()
        .any(|s| lower.starts_with(s))
        .then(|| script_failed_notice(name, id, vetted_detail(text)))
}
pub fn blocked_config_notice(name: &str, reason: &str) -> String {
    format!("⛔ Cron '{name}' did not run. {} Nothing was charged. Amateras will retry at the next scheduled time without repeating this alert. Check `amateras cron doctor`.",sentence(reason))
}
crate::hermes_cli::config::readers! {
    Cfg {
        model,
    }
}

crate::native::patterns::compiled!(
    HTTP_STATUS_IN_TEXT_PATTERN,
    r#"(?i)(?:\bHTTP\b|\bError code\b|\bstatus(?: code)?\b)\W{0,3}(\b[45]\d\d\b)"#
);

crate::native::patterns::compiled!(
    LEADING_EXC_TYPE_PATTERN,
    r#"\A(?:^(?:[\w.]+\.)?([A-Z]\w*(?:Error|Timeout|Exception))\s*:)"#
);

crate::native::inputs::fields! {
    @module result_inputs;
    Model {
        provider || "",
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        model,
    }
}

crate::native::inputs::normalized! {
    Model {
        provider_strip ["provider"] trim true true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn extracts_status_and_exception_without_guessing_from_arbitrary_numbers() {
        let reason =
            classify_cron_failure_reason("api.BadRequestError: HTTP 429", |_, name, code| {
                assert_eq!(name, Some("BadRequestError"));
                assert_eq!(code, Some(429));
                "rate_limit".into()
            });
        assert_eq!(reason, "rate_limit");
        assert_eq!(http_status("retry in 403 seconds"), None);
        assert_eq!(http_status("status code: 503"), Some(503));
    }
    #[test]
    fn arbitrary_stderr_and_command_arguments_never_enter_notices() {
        let unsafe_text = "Script exited with code -7: secret output";
        assert_eq!(
            script_failure_summary(unsafe_text),
            "Script exited with code -7"
        );
        assert!(!source_failure_notice("x", "id", unsafe_text)
            .unwrap()
            .contains("secret"));
        assert_eq!(
            script_failure_summary("Script not found: /a/b.sh --secret"),
            "Script not found"
        );
        assert_eq!(
            script_failure_summary("Script not found: /a/b.sh. Cron scripts test"),
            "Script not found: /a/b.sh"
        );
    }
}
