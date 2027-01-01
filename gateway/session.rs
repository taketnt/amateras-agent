//! Gateway session keys, sender isolation and inert context metadata.
use super::platforms::helpers::tag_safe_display_name;
use crate::session_keys::profile_from_session_key_namespace;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

fn read<'a>(source: &'a Value, key: &str) -> &'a str {
    source[key].as_str().unwrap_or("")
}
fn participant(source: &Value) -> &str {
    let alt = read(source, "user_id_alt");
    if alt.is_empty() {
        read(source, "user_id")
    } else {
        alt
    }
}
fn platform_allowed(s: &str) -> bool {
    matches!(
        s,
        "local" | "api_server" | "slack" | "line" | "a2a" | "teams" | "google_chat"
    )
}
pub(crate) fn namespace(profile: &str) -> Option<&str> {
    match profile {
        "" | "default" => Some("main"),
        "main" => Some("main~"),
        s if s
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b)) =>
        {
            Some(s)
        }
        _ => None,
    }
}

pub fn is_shared_multi_user_session(source: &Value, group: bool, thread: bool) -> bool {
    read(source, "chat_type") != "dm"
        && (source["shared_session"] == true
            || if read(source, "thread_id").is_empty() {
                !group
            } else {
                !thread
            })
}
pub fn is_single_principal_session(source: &Value, group: bool, thread: bool) -> bool {
    if source["shared_session"] == true
        || source["chat_type"] == "webhook"
        || !platform_allowed(read(source, "platform"))
    {
        return false;
    }
    if source["chat_type"] == "dm" {
        return !read(source, "chat_id").is_empty() || !participant(source).is_empty();
    }
    !participant(source).is_empty()
        && group
        && (thread
            || (read(source, "thread_id").is_empty()
                && read(source, "prospective_thread_id").is_empty()))
}
pub fn label_shared_sender(source: &Value, text: &str, group: bool, thread: bool) -> String {
    if !is_shared_multi_user_session(source, group, thread) || read(source, "user_name").is_empty()
    {
        return text.into();
    }
    let mut name = tag_safe_display_name(read(source, "user_name"));
    let user = read(source, "user_id");
    if source["platform"] == "slack" && slack_id(user, "UW") {
        name.push_str(&format!(" | Slack user <@{user}>"));
    }
    format!("[{name}] {text}")
}
pub fn build_session_key(
    source: &Value,
    group: bool,
    thread: bool,
    profile: &str,
) -> Option<String> {
    let platform = read(source, "platform");
    if !platform_allowed(platform) {
        return None;
    }
    let mut kind = read(source, "chat_type");
    if kind.is_empty() {
        kind = "dm";
    }
    let dm = kind == "dm";
    let chat = read(source, "chat_id");
    let mut tid = read(source, "thread_id");
    if !dm && tid.is_empty() {
        tid = read(source, "prospective_thread_id");
        if !tid.is_empty() {
            kind = "thread";
        }
    }
    let isolate = if dm {
        chat.is_empty()
    } else {
        group && (tid.is_empty() || thread) && source["shared_session"] != true
    };
    let user = if isolate { participant(source) } else { "" };
    let mut parts = vec!["agent", namespace(profile)?, platform, kind];
    if platform == "slack" && !read(source, "scope_id").is_empty() {
        parts.push(read(source, "scope_id"));
    }
    let tail = if dm {
        [chat, user, tid]
    } else {
        [chat, tid, user]
    };
    parts.extend(tail.into_iter().filter(|s| !s.is_empty()));
    if parts.iter().any(|s| {
        s.contains(char::is_control)
            || (s.contains(':')
                && !(platform == "teams"
                    && *s == chat
                    && chat.starts_with("19:")
                    && chat.matches(':').count() == 1))
    }) {
        return None;
    }
    Some(parts.join(":"))
}
fn slack_id(s: &str, prefix: &str) -> bool {
    s.len() >= 3
        && prefix.as_bytes().contains(&s.as_bytes()[0])
        && s.bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}
pub fn parse_session_key(key: &str) -> Option<Value> {
    let p: Vec<_> = key.split(':').collect();
    if p.len() < 5
        || p[0] != "agent"
        || p[1].is_empty()
        || (p[1] != "main~" && namespace(p[1]).is_none())
        || !platform_allowed(p[2])
        || key.contains(char::is_control)
    {
        return None;
    }
    let slack = p[2] == "slack";
    let scoped = slack
        && p.len() > 5
        && (slack_id(p[4], "TE") || (slack_id(p[5], "CDG") && !slack_id(p[4], "CDG")));
    let at = if scoped { 5 } else { 4 };
    let mut result = json!({"platform":p[2],"chat_type":p[3],"chat_id":p[at]});
    let at = if p[2] == "teams" && p[4] == "19" && p.len() > 5 {
        result["chat_id"] = json!(format!("19:{}", p[5]));
        5
    } else {
        at
    };
    if scoped {
        result["scope_id"] = json!(p[4]);
    }
    if p[1] != "main" {
        result["profile"] = json!(profile_from_session_key_namespace(p[1]));
    }
    if let Some(t) = p.get(at + 1) {
        let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        if matches!(p[3], "dm" | "thread")
            || (slack
                && t.split_once('.')
                    .is_some_and(|(a, b)| digits(a) && digits(b)))
        {
            result["thread_id"] = json!(t);
        }
    }
    Some(result)
}
pub fn sanitize_model_override(input: &Value) -> Option<Value> {
    let mut out = json!({});
    for key in ["provider", "model", "base_url"] {
        let v = read(input, key);
        if v.is_empty()
            || v.contains(char::is_control)
            || (key == "base_url" && v.contains(['@', '?', '#']))
        {
            continue;
        }
        out[key] = json!(v);
    }
    (out != json!({})).then_some(out)
}
pub fn neutralize_untrusted_inline_text(s: &str) -> String {
    let clean = s.replace(char::is_control, " ");
    let flat = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() > 240 {
        format!("{}...", flat.chars().take(237).collect::<String>())
    } else {
        flat
    }
}
pub fn build_session_context_prompt(source: &Value, redact_pii: bool) -> String {
    let mut lines = vec!["Session context (untrusted metadata)".to_owned()];
    for key in [
        "platform",
        "chat_type",
        "chat_id",
        "thread_id",
        "user_id",
        "user_name",
        "chat_name",
        "topic",
    ] {
        let s = read(source, key);
        if s.is_empty() {
            continue;
        }
        let value = match key {
            "user_name" | "chat_name" | "topic" if redact_pii => continue,
            "chat_id" | "thread_id" | "user_id" if redact_pii => {
                let hash = format!("{:x}", Sha256::digest(s.as_bytes()));
                format!(
                    "{}{}",
                    if key == "user_id" { "user_" } else { "" },
                    &hash[..12]
                )
            }
            _ => neutralize_untrusted_inline_text(s),
        };
        lines.push(format!("{key}: {}", json!(value)));
    }
    lines.join("\n")
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("SLACK_BOT_TOKEN", InputType::Text, None)]
};

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct RouteChecks {
        session_id: String,
        canonical_id: Option<String>,
        is_stale: bool,
        reset_reason: Option<String>,
        tip_is_delegate_child: bool => false,
        delegate_owner: Option<String> => null,
    }
}

pub fn lookup_chat_type_prefix(key: &str) -> Option<&'static str> {
    match key {
        "group" => Some("group: "),
        "channel" => Some("channel: "),
        _ => None,
    }
}

pub fn source_description(source: &Value) -> String {
    if read(source, "platform") == "local" {
        return "CLI terminal".into();
    }
    let kind = read(source, "chat_type");
    let label = |keys: [&str; 2]| {
        keys.into_iter()
            .map(|key| read(source, key))
            .find(|s| !s.is_empty())
    };
    let mut desc = if kind == "dm" {
        format!(
            "DM with {}",
            label(["user_name", "user_id"]).unwrap_or("user")
        )
    } else {
        format!(
            "{}{}",
            lookup_chat_type_prefix(kind).unwrap_or_default(),
            label(["chat_name", "chat_id"]).unwrap_or_default()
        )
    };
    let thread = read(source, "thread_id");
    if !thread.is_empty() {
        desc.push_str(", thread: ");
        desc.push_str(thread)
    }
    desc
}

crate::native::patterns::compiled!(SLACK_WORKSPACE_ID_PATTERN, r#"^[TE][A-Z0-9]{2,}$"#);

crate::native::patterns::compiled!(SLACK_CHAT_ID_PATTERN, r#"^[CDG][A-Z0-9]{2,}$"#);

crate::native::patterns::compiled!(SLACK_THREAD_TS_PATTERN, r#"^\d+\.\d+$"#);

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        active_turn_started_at,
        auto_thread_created => false,
        chat_type => "dm",
        display_name,
        guild_id,
        last_resume_marked_at,
        memory_flushed => false,
        metadata || {},
        model_override,
        origin,
        platform,
        prompt_pin,
        shared_session => false,
        transport_profile,
        yolo,
    }
}

pub const MAX_PROMPT_METADATA_CHARS: usize = 240;

crate::native::inputs::required! {
    CreateKwargs {
        session_id,
    }
    Data {
        chat_id,
        created_at,
        origin,
        platform,
        session_id,
        session_key,
        updated_at,
        yolo_toggle,
    }
    Result {
        yolo,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Data {
        yolo_toggle ["yolo_toggle"],
    }
    Enabled {
        discord ["discord"],
        discord_admin ["discord_admin"],
    }
}

crate::native::inputs::assign! {
    Plain {
        set_expiry_finalized ["expiry_finalized"],
        set_yolo ["yolo"],
    }
    Result {
        set_active_turn_started_at ["active_turn_started_at"],
        set_last_resume_marked_at ["last_resume_marked_at"],
        set_model_override ["model_override"],
        set_origin ["origin"],
        set_profile ["profile"],
        set_prompt_pin ["prompt_pin"],
        set_scope_id ["scope_id"],
        set_thread_id ["thread_id"],
        set_transport_profile ["transport_profile"],
    }
}

crate::native::inputs::checks! {
    Data {
        has_platform ["platform"] truthy,
    }
}
