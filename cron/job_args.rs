//! Job argument projection, validation and local delivery guidance. Provider,
//! session and scheduler facts are supplied by the caller, without network I/O.
use super::{
    jobs_error_text::sanitize_persisted_error,
    jobs_normalize::{normalize_context_from, truthy, value_text},
    jobs_time::oneshot_instant,
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

pub const THREAD_HORIZON_MINUTES: u64 = 60;
pub fn first_fire_within_thread_horizon(parsed: &Value, timezone: Option<&str>, now: f64) -> bool {
    parsed["kind"] == "once"
        && parsed["run_at"]
            .as_str()
            .and_then(|s| oneshot_instant(s, timezone))
            .is_some_and(|t| (0.0..=THREAD_HORIZON_MINUTES as f64 * 60.).contains(&(t - now)))
}
pub fn origin_from_env(
    env: &BTreeMap<String, String>,
    async_delivery: bool,
    schedule: &Value,
    timezone: Option<&str>,
    now: f64,
) -> Option<Value> {
    if !async_delivery {
        return None;
    }
    let read = |k: &str| {
        env.get(&format!("AMATERAS_SESSION_{k}"))
            .map(String::as_str)
            .filter(|s| !s.is_empty())
    };
    let platform = read("PLATFORM")?;
    let chat_id = read("CHAT_ID")?;
    let mut thread = read("THREAD_ID");
    if platform == "slack"
        && thread.is_some()
        && thread == read("MESSAGE_ID")
        && !first_fire_within_thread_horizon(schedule, timezone, now)
    {
        thread = None
    }
    Some(
        json!({"platform":platform,"chat_id":chat_id,"thread_id":thread,"chat_name":read("CHAT_NAME"),"user_id":read("USER_ID"),"scope_id":read("SCOPE_ID")}),
    )
}

pub fn local_delivery_notice(
    job: &Value,
    user_deliver: Option<&str>,
    targets: Option<&[Value]>,
    stateless_session: bool,
) -> Option<String> {
    if user_deliver
        .unwrap_or_default()
        .trim()
        .eq_ignore_ascii_case("local")
    {
        return None;
    }
    if let Some(targets) = targets.filter(|t| !t.is_empty()) {
        if stateless_session {
            if let Some(t) = targets
                .iter()
                .find(|v| v["_resolved_from"] == "origin_fallback")
            {
                return Some(format!(
                    "This HTTP API session cannot receive cron delivery. Reports will go to {}:{}.",
                    value_text(&t["platform"]),
                    value_text(&t["chat_id"])
                ));
            }
        }
        return None;
    }
    if targets.is_none() && truthy(&job["origin"]) {
        return None;
    }
    Some("This job saves its output locally. Use cronjob(action='list') to view it or select a connected delivery platform such as Slack.".into())
}

pub fn mode_guidance_notes(job: &Value, user_deliver: Option<&str>) -> Vec<String> {
    let mut notes = Vec::new();
    if truthy(&job["monitor_script"]) || truthy(&job["monitor_url"]) {
        notes.push("Monitor mode runs the agent on the first tick and each time the source bytes change. Keep output stable between changes.".into())
    }
    if truthy(&job["no_agent"]) {
        notes.push("Script mode sends nonempty stdout verbatim and alerts on errors or timeout. Prompts and skills are ignored.".into())
    }
    let deliver = user_deliver.unwrap_or_default().trim().to_lowercase();
    if deliver.split(',').any(|s| s == "all") {
        notes.push("All connected delivery channels are resolved at fire time, excluding bot-chat targets.".into())
    }
    if deliver.starts_with("bot-chat:") {
        notes.push(
            "Targeting another profile's Bot Chat costs that bot an agent turn per run.".into(),
        )
    }
    for target in deliver.split(',').map(str::trim) {
        if let Some((platform, id)) = target.split_once(':') {
            if !matches!(platform, "bot-chat" | "room" | "sms")
                && !id.is_empty()
                && !id.contains(':')
                && !id.starts_with('#')
            {
                notes.push(format!(
                    "'{target}' has no thread_id. Delivery goes to the main chat."
                ));
                break;
            }
        }
    }
    notes
}

pub fn split_monitor_arg<'a>(
    monitor: Option<&'a str>,
    script: Option<&'a str>,
    url: Option<&'a str>,
) -> (Option<&'a str>, Option<&'a str>) {
    let Some(value) = monitor.map(str::trim) else {
        return (script, url);
    };
    let lower = value.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        (Some(""), Some(value))
    } else {
        (Some(value), Some(""))
    }
}
pub fn repeat_display(job: &Value) -> String {
    let rep = &job["repeat"];
    let times = &rep["times"];
    let count = rep.get("completed").cloned().unwrap_or(json!(0));
    if times.is_null() {
        "forever".into()
    } else if times == 1 {
        if count == 0 {
            "once".into()
        } else {
            "1/1".into()
        }
    } else if truthy(&count) {
        format!("{}/{}", value_text(&count), value_text(times))
    } else {
        format!("{} times", value_text(times))
    }
}
pub fn clean_str_list(items: &Value) -> Vec<String> {
    normalize_context_from(items).unwrap_or_default()
}
pub fn canonical_skills(skill: &Value, skills: &Value) -> Vec<String> {
    let values = if skills.is_null() { skill } else { skills };
    let mut seen = BTreeSet::new();
    let slice = values
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_else(|| std::slice::from_ref(values));
    slice
        .iter()
        .filter(|v| truthy(v))
        .map(|v| value_text(v).trim().to_owned())
        .filter(|s| !s.is_empty() && seen.insert(s.clone()))
        .collect()
}
pub fn normalize_optional_job_value(value: &Value, strip_trailing_slash: bool) -> Option<String> {
    if value.is_null() {
        return None;
    }
    let raw = value_text(value);
    let s = raw.trim();
    let s = if strip_trailing_slash {
        s.trim_end_matches('/')
    } else {
        s
    };
    (!s.is_empty()).then(|| s.into())
}
pub fn normalize_deliver_param(value: &Value) -> Option<String> {
    if value.is_array() {
        normalize_context_from(value).map(|v| v.join(","))
    } else {
        normalize_optional_job_value(value, false)
    }
}
pub fn validate_bot_chat_deliver(
    deliver: Option<&str>,
    profile_exists: impl Fn(&str) -> Option<bool>,
) -> Option<String> {
    for part in deliver?.split(',').map(str::trim) {
        let Some((kind, name)) = part.split_once(':') else {
            continue;
        };
        let name = name.trim();
        if !kind.eq_ignore_ascii_case("bot-chat") || name.is_empty() {
            continue;
        }
        match profile_exists(name){
            None=>return Some(format!("invalid bot-chat profile name '{name}'")),
            Some(false)=>return Some(format!("bot-chat delivery profile '{name}' not found on this gateway's machine. Check amateras profile list or omit the name.")),
            _=>{}
        }
    }
    None
}

pub fn resolve_cron_context_deliver(
    deliver: Option<&str>,
    env: &BTreeMap<String, String>,
) -> Option<String> {
    let read = |name: &str| {
        env.get(&format!("AMATERAS_CRON_{name}"))
            .map(String::as_str)
            .unwrap_or_default()
            .trim()
    };
    if !matches!(
        read("SESSION").to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    ) {
        return deliver.map(str::to_owned);
    }
    let platform = read("AUTO_DELIVER_PLATFORM");
    let chat = read("AUTO_DELIVER_CHAT_ID");
    let thread = read("AUTO_DELIVER_THREAD_ID");
    let creator = if platform.is_empty() || chat.is_empty() {
        "local".into()
    } else if thread.is_empty() {
        format!("{platform}:{chat}")
    } else {
        format!("{platform}:{chat}:{thread}")
    };
    let mut resolved = Vec::new();
    for part in deliver
        .unwrap_or("origin")
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let target = if part.eq_ignore_ascii_case("origin") {
            creator.as_str()
        } else {
            part
        };
        if !resolved.contains(&target) {
            resolved.push(target)
        }
    }
    (!resolved.is_empty()).then(|| resolved.join(","))
}

pub fn validate_cron_script_path(script: Option<&str>, scripts_dir: &Path) -> Result<(), String> {
    let Some(raw) = script.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(());
    };
    if raw.starts_with(['/', '~', '\\']) || raw.as_bytes().get(1) == Some(&b':') {
        return Err(format!(
            "Script path must be relative to {}/. Got absolute or home-relative path: '{raw}'.",
            scripts_dir.display()
        ));
    }
    std::fs::create_dir_all(scripts_dir).map_err(|e| e.to_string())?;
    let root = scripts_dir.canonicalize().map_err(|e| e.to_string())?;
    let path = root.join(raw);
    let escaped = || format!("Script path escapes the scripts directory via traversal: '{raw}'");
    if Path::new(raw)
        .components()
        .any(|c| c == std::path::Component::ParentDir)
    {
        return Err(escaped());
    }
    let resolved = path
        .canonicalize()
        .map_err(|_| format!("Script file not found: {}.", path.display()))?;
    if !resolved.starts_with(&root) {
        return Err(escaped());
    }
    if !resolved.is_file() {
        return Err(format!("Script file not found: {}.", path.display()));
    }
    Ok(())
}
pub fn apply_continuity(context_from: &Value, continuity: bool) -> Option<Vec<String>> {
    let mut refs = clean_str_list(context_from);
    if !continuity {
        refs.retain(|s| !s.eq_ignore_ascii_case("self"))
    } else if !refs.iter().any(|s| s.eq_ignore_ascii_case("self")) {
        refs.push("self".into())
    }
    (!refs.is_empty()).then_some(refs)
}
pub fn validate_context_from_refs(
    refs: &[String],
    exists: impl Fn(&str) -> bool,
) -> Option<String> {
    refs.iter().find(|s|!s.trim().eq_ignore_ascii_case("self")&&!exists(s)).map(|id|format!("context_from job '{id}' not found. Use cronjob(action='list') to see available jobs."))
}

/// The application supplies canonical origins and its configured provider
/// endpoints. This interface neither requests nor exposes credential values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Origin {
    pub scheme: String,
    pub host: String,
    pub port: Option<u16>,
    pub loopback: bool,
}
pub trait EndpointPolicy {
    fn origin(&self, url: &str) -> Option<Origin>;
    fn configured_endpoints(&self, provider: &str) -> Option<Vec<String>>;
    fn custom_uses_stored_key(&self, url: &str) -> bool;
}

pub fn endpoint_for(
    base_url: &str,
    configured: &str,
    policy: &impl EndpointPolicy,
) -> Option<String> {
    let want = policy.origin(configured)?;
    let got = policy.origin(base_url)?;
    if want.host.is_empty()
        || got.host.is_empty()
        || want.scheme != got.scheme
        || want.port != got.port
    {
        return None;
    }
    if want.host == got.host {
        return Some(base_url.to_owned());
    }
    if !want.loopback || !got.loopback {
        return None;
    }
    let authority = configured
        .split_once("://")?
        .1
        .split(['/', '?', '#'])
        .next()?
        .rsplit('@')
        .next()?;
    let (scheme, rest) = base_url.split_once("://")?;
    let suffix = &rest[rest.find(['/', '?', '#']).unwrap_or(rest.len())..];
    Some(format!("{scheme}://{authority}{suffix}"))
}

pub fn cron_base_url_route(
    provider: Option<&str>,
    base: &str,
    policy: &impl EndpointPolicy,
) -> Result<String, String> {
    let provider = provider
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or("base_url override requires an explicit provider.")?;
    let endpoints = policy.configured_endpoints(provider).ok_or_else(|| {
        format!("Unable to validate base_url override for provider '{provider}'; refused.")
    })?;
    if provider.eq_ignore_ascii_case("custom") {
        policy.origin(base).ok_or("It is not a valid URL.")?;
        if !policy.custom_uses_stored_key(base) {
            return Ok(base.into());
        }
    }
    let mut first = None;
    for configured in endpoints {
        if let Some(url) = endpoint_for(base, &configured, policy) {
            if url == base {
                return Ok(url);
            }
            first.get_or_insert(url);
        }
    }
    first.ok_or_else(||format!("base_url is not allowed for provider '{provider}'. Stored credentials require the configured scheme, hostname and port."))
}
pub fn validate_cron_base_url(
    provider: Option<&str>,
    base_url: Option<&str>,
    policy: &impl EndpointPolicy,
) -> Option<String> {
    let base = base_url?.trim().trim_end_matches('/');
    if base.is_empty() {
        None
    } else {
        cron_base_url_route(provider, base, policy).err()
    }
}
/// Validate at the write boundary before using this send-time rewrite.
pub fn cron_send_base_url(
    provider: Option<&str>,
    base_url: Option<&str>,
    policy: &impl EndpointPolicy,
) -> Option<String> {
    let original = base_url.filter(|v| !v.is_empty())?;
    let base = original.trim().trim_end_matches('/');
    if !base.is_empty() {
        if let Ok(url) = cron_base_url_route(provider, base, policy) {
            if url != base {
                return Some(url);
            }
        }
    }
    Some(original.into())
}

pub fn format_job(job: &Value) -> Value {
    let prompt = job["prompt"].as_str().unwrap_or_default();
    let skills = canonical_skills(&job["skill"], &job["skills"]);
    let id = job["id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or("unknown");
    let name = job["name"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| {
            if !prompt.is_empty() {
                prompt.chars().take(50).collect()
            } else {
                skills.first().cloned().unwrap_or_else(|| id.into())
            }
        });
    let mut preview = prompt.chars().take(100).collect::<String>();
    if preview.len() != prompt.len() {
        preview.push_str("...")
    }
    let mut result = json!({"job_id":id,"name":name,"skill":skills.first(),"skills":skills,"prompt_preview":preview,
    "pinned":job["model"].as_str().is_some_and(|s|!s.trim().is_empty()),
    "schedule":job["schedule_display"].as_str().filter(|s|!s.is_empty()).unwrap_or("?"),
    "repeat":repeat_display(job),"deliver":job.get("deliver").cloned().unwrap_or(json!("local")),
    "enabled":job.get("enabled").cloned().unwrap_or(json!(true)),"state":super::jobs::effective_job_state(job)});
    for key in [
        "model",
        "provider",
        "base_url",
        "next_run_at",
        "last_run_at",
        "last_status",
        "last_delivery_error",
        "last_delivery_unverified",
        "last_fire_error",
        "last_error",
        "paused_at",
        "paused_reason",
    ] {
        result[key] = job[key].clone();
    }
    if truthy(&job["last_error"]) {
        result["last_error"] = sanitize_persisted_error(&value_text(&job["last_error"])).into();
    }
    for key in [
        "script",
        "reasoning_effort",
        "monitor_script",
        "monitor_url",
        "monitor_state",
        "no_agent",
        "enabled_toolsets",
        "workdir",
        "interpreter",
        "timezone",
    ] {
        if truthy(&job[key]) {
            result[key] = if key == "no_agent" {
                json!(true)
            } else {
                job[key].clone()
            };
        }
    }
    let mut refs = clean_str_list(&job["context_from"]);
    refs.retain(|r| {
        if r.eq_ignore_ascii_case("self") || r == id {
            result["continuity"] = json!(true);
            false
        } else {
            true
        }
    });
    if !refs.is_empty() {
        result["context_from"] = json!(refs)
    }
    if job["attach_to_session"].is_boolean() {
        result["attach_to_session"] = job["attach_to_session"].clone()
    }
    result
}
pub fn gateway_liveness_notice(running: Option<bool>, plural: bool) -> Value {
    let mut result = json!({"gateway_running":running});
    if running == Some(false) {
        let subject = if plural {
            "these jobs are saved"
        } else {
            "this job is saved"
        };
        result["warning"]=format!("The Amateras gateway is not running. {subject} but will not fire until the gateway starts.").into();
    }
    result
}
crate::hermes_cli::config::readers! {
    Cfg {
        model,
    }
    ModelCfg {
        base_url,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        base_url,
    }
    Job {
        attach_to_session,
        base_url,
        context_from || [],
        deliver => "local",
        enabled => true,
        last_delivery_error,
        last_delivery_unverified,
        last_error,
        last_fire_error,
        last_run_at,
        last_status,
        monitor_script,
        monitor_url,
        name,
        next_run_at,
        no_agent,
        origin,
        paused_at,
        paused_reason,
        prompt || "",
        provider,
        repeat || {},
        schedule_display,
        skill,
        skills,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Parsed {
        kind,
        run_at,
    }
}

crate::native::inputs::required! {
    Job {
        attach_to_session,
        last_error,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Job {
        monitor_script_or_monitor_url ["monitor_script", "monitor_url"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        model,
    }
    ModelCfg {
        base_url,
    }
    Rep {
        completed => 0,
        times,
    }
}

crate::native::inputs::assign! {
    Result {
        set_attach_to_session ["attach_to_session"],
        set_context_from ["context_from"],
        set_continuity ["continuity"] => true,
    }
}

crate::native::inputs::checks! {
    Job {
        has_monitor_script ["monitor_script"] truthy,
        has_monitor_url ["monitor_url"] truthy,
        has_no_agent ["no_agent"] truthy,
        has_origin ["origin"] truthy,
    }
    Parsed {
        kind_is_not_once ["kind"] ne => "once",
    }
}

crate::native::inputs::normalized! {
    Job {
        model_strip ["model"] trim true true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn synthetic_slack_thread_has_a_one_hour_horizon() {
        let env = ["PLATFORM", "CHAT_ID", "THREAD_ID", "MESSAGE_ID"]
            .into_iter()
            .zip(["slack", "chat", "ts", "ts"])
            .map(|(k, v)| (format!("AMATERAS_SESSION_{k}"), v.into()))
            .collect();
        let schedule = json!({"kind":"once","run_at":"2026-01-01T01:00:00Z"});
        let now = super::super::jobs_time::parse_iso("2026-01-01T00:00:00Z").unwrap();
        assert_eq!(
            origin_from_env(&env, true, &schedule, None, now).unwrap()["thread_id"],
            "ts"
        );
        assert_eq!(
            origin_from_env(&env, true, &schedule, None, now - 1.).unwrap()["thread_id"],
            Value::Null
        );
        assert!(origin_from_env(&env, false, &schedule, None, now).is_none());
    }
    #[test]
    fn job_projection_keeps_continuity_and_explicit_false() {
        let job = json!({"id":"a","context_from":["a","x","self"],"skills":["s"," s ","t"],"attach_to_session":false,"repeat":{"times":4,"completed":2}});
        let display = format_job(&job);
        assert_eq!(display["skills"], json!(["s", "t"]));
        assert_eq!(display["continuity"], true);
        assert_eq!(display["context_from"], json!(["x"]));
        assert_eq!(display["attach_to_session"], false);
        assert_eq!(display["repeat"], "2/4");
    }
}

#[cfg(test)]
mod endpoint_tests {
    use super::*;
    struct Policy;
    impl EndpointPolicy for Policy {
        fn origin(&self, url: &str) -> Option<Origin> {
            let (scheme, tail) = url.split_once("://")?;
            let (host, port) = tail.split('/').next()?.split_once(':')?;
            Some(Origin {
                scheme: scheme.into(),
                host: host.into(),
                port: Some(port.parse().ok()?),
                loopback: matches!(host, "localhost" | "127.0.0.1"),
            })
        }
        fn configured_endpoints(&self, provider: &str) -> Option<Vec<String>> {
            (provider == "local").then(|| vec!["http://localhost:8080".into()])
        }
        fn custom_uses_stored_key(&self, _: &str) -> bool {
            true
        }
    }
    #[test]
    fn local_alias_keeps_path_without_changing_ports() {
        assert_eq!(
            cron_base_url_route(Some("local"), "http://127.0.0.1:8080/v1", &Policy).unwrap(),
            "http://localhost:8080/v1"
        );
        for url in [
            "https://localhost:8080",
            "http://localhost:8081",
            "http://example.org:8080",
        ] {
            assert!(cron_base_url_route(Some("local"), url, &Policy).is_err());
        }
        assert!(cron_base_url_route(None, "http://localhost:8080", &Policy).is_err());
    }
}
