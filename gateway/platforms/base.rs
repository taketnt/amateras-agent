//! Shared platform facade. All I/O destinations and profile scopes come from the host.
use super::{
    base_chunking::{chunk_markdown_message, fitting_prefix},
    base_image_sniff::looks_like_image,
    base_kanban_media,
    base_media_flags::pad_inline_flags,
    base_streaming_tts::streaming_tts_should_skip_whole_file,
};
pub use crate::gateway::platform_adapter::{
    PlatformAdapter as BasePlatformAdapter, Receipt as SendResult,
};
use crate::gateway::{
    media_policy::MediaPolicy,
    platform_adapter::{dispatch_checked, Dispatch, Inbound, Outbound},
    slash_commands::supported,
    stream_consumer_think,
};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    time::SystemTime,
};

pub const DEFAULT_INBOUND_MEDIA_MAX_BYTES: u64 = 128 * 1024 * 1024;
pub const AUDIO_EXTS: [&str; 7] = ["ogg", "opus", "mp3", "m2a", "wav", "m4a", "flac"];
pub const VIDEO_EXTS: [&str; 6] = ["mp4", "mov", "avi", "mkv", "webm", "3gp"];
pub const IMAGE_EXTS: [&str; 5] = ["jpg", "jpeg", "png", "webp", "gif"];
pub fn sqlite_files(name: &str) -> [String; 4] {
    ["", "-wal", "-shm", "-journal"].map(|s| format!("{name}{s}"))
}
pub fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}
pub fn fit_prefix(
    text: &str,
    budget: usize,
    measure: &dyn Fn(&str) -> usize,
    suffix: &str,
) -> String {
    let n = fitting_prefix(text, budget, measure);
    if n == text.len() {
        text.into()
    } else {
        format!("{}{suffix}", &text[..n])
    }
}
pub fn truncate_message(
    text: &str,
    budget: usize,
    measure: Option<&dyn Fn(&str) -> usize>,
) -> Vec<String> {
    if budget == 0 {
        return vec![];
    }
    chunk_markdown_message(text, budget, measure)
}
pub fn thread_metadata_for_source(source: &Value) -> Value {
    let mut m = json!({});
    if !source["thread_id"].is_null() {
        m["thread_id"] = source["thread_id"].clone();
    }
    if source["platform"] == "slack" && source["scope_id"].as_str().is_some_and(|s| !s.is_empty()) {
        m["slack_team_id"] = source["scope_id"].clone();
    }
    if m.as_object().is_none_or(|m| m.is_empty()) {
        return Value::Null;
    }
    if let Some(p) = source["profile"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        m["amateras_profile"] = json!(p);
    }
    m
}
pub fn mark_notify_metadata(mut m: Value) -> Value {
    if !m.is_object() {
        m = json!({});
    }
    m["notify"] = json!(true);
    m
}
pub fn reply_anchor_for_event(e: &Value, thread_anchor: bool) -> Option<&str> {
    if let Some(anchor) = e["reply_anchor_override"].as_str() {
        return Some(anchor);
    }
    if e["internal"] == true
        || (e["source"]["platform"] == "slack"
            && e["raw_message"]["_amateras_no_thread_response"] == true)
    {
        return None;
    }
    if thread_anchor
        && e["source"]["thread_id"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
    {
        if let Some(anchor) = e["reply_to_message_id"].as_str().filter(|s| !s.is_empty()) {
            return Some(anchor);
        }
    }
    e["message_id"].as_str()
}
pub fn text_reply(event: &Value, text: &str, thread_anchor: bool) -> Option<Outbound> {
    let source = &event["source"];
    if !supported(source["platform"].as_str()?) || text.is_empty() {
        return None;
    }
    let meta = thread_metadata_for_source(source);
    Some(Outbound {
        chat_id: source["chat_id"].as_str().filter(|s| !s.is_empty())?.into(),
        text: text.into(),
        reply_to: reply_anchor_for_event(event, thread_anchor).map(str::to_owned),
        thread_id: source["thread_id"].as_str().map(str::to_owned),
        metadata: (!meta.is_null()).then_some(meta),
        ..Default::default()
    })
}
pub fn dispatch_inbound(platform: &str, host: &dyn Dispatch, event: Inbound) -> Result<(), String> {
    if !supported(platform) || event.is_own_message {
        return Err("platform intake denied".into());
    }
    dispatch_checked(host, event)
}
pub fn resolve_channel_prompt<'a>(
    extra: &'a Value,
    chat: &str,
    parent: Option<&str>,
) -> Option<&'a str> {
    [Some(chat), parent]
        .into_iter()
        .flatten()
        .filter(|s| !s.is_empty())
        .find_map(|id| {
            extra["channel_prompts"][id]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
}
pub fn resolve_channel_skills(
    extra: &Value,
    chat: &str,
    parent: Option<&str>,
) -> Option<Vec<String>> {
    let bindings = extra["channel_skill_bindings"].as_array()?;
    for id in [Some(chat), parent]
        .into_iter()
        .flatten()
        .filter(|s| !s.is_empty())
    {
        for item in bindings.iter().filter(|r| r["id"] == id) {
            let v = if item["skills"].is_null() {
                &item["skill"]
            } else {
                &item["skills"]
            };
            let mut skills = Vec::new();
            for name in v
                .as_str()
                .into_iter()
                .chain(v.as_array().into_iter().flatten().filter_map(Value::as_str))
                .map(str::trim)
            {
                if !name.is_empty() && !skills.iter().any(|s| s == name) {
                    skills.push(name.to_string());
                }
            }
            if !skills.is_empty() {
                return Some(skills);
            }
        }
    }
    None
}
pub fn inbound_limit(config: &Value) -> u64 {
    let raw = &config["gateway"]["max_inbound_media_bytes"];
    raw.as_i64()
        .or_else(|| raw.as_str()?.trim().parse().ok())
        .map(|n| n.max(0) as u64)
        .unwrap_or(DEFAULT_INBOUND_MEDIA_MAX_BYTES)
}
pub fn read_body_with_limit<B: AsRef<[u8]>>(
    chunks: impl IntoIterator<Item = Result<B, String>>,
    declared: Option<u64>,
    limit: u64,
    image: bool,
) -> Result<Vec<u8>, String> {
    if limit > 0 && declared.is_some_and(|n| n > limit) {
        return Err("declared media too large".into());
    }
    let mut data = Vec::new();
    for chunk in chunks {
        let chunk = chunk?;
        let bytes = chunk.as_ref();
        let n = data
            .len()
            .checked_add(bytes.len())
            .ok_or("media too large")?;
        if limit > 0 && n as u64 > limit {
            return Err("media too large".into());
        }
        data.try_reserve(bytes.len())
            .map_err(|_| "cannot allocate media buffer")?;
        data.extend_from_slice(bytes);
    }
    if image && !looks_like_image(&data) {
        return Err("invalid image".into());
    }
    Ok(data)
}
pub struct MediaScope {
    pub enabled: bool,
    pub policy: MediaPolicy,
    pub allowed: Vec<PathBuf>,
    pub denied: Vec<PathBuf>,
}
impl MediaScope {
    pub fn new(profile: &Path, home: &Path, policy: MediaPolicy, enabled: bool) -> Self {
        let mut allowed: Vec<_> = [
            "images",
            "audio",
            "videos",
            "documents",
            "screenshots",
            "generated",
        ]
        .map(|k| profile.join("cache").join(k))
        .into();
        allowed.extend(std::env::split_paths(&policy.allow_dirs).filter(|p| p.is_absolute()));
        allowed.extend(base_kanban_media::attachment_roots(profile, home, None));
        let mut denied = base_kanban_media::board_db_paths(profile);
        for k in ["state.db", "kanban.db"] {
            denied.extend(sqlite_files(k).map(|f| profile.join(f)));
        }
        denied.extend(
            [
                ".ssh",
                ".aws",
                ".gnupg",
                ".kube",
                ".docker",
                ".config",
                ".azure",
                ".gcloud",
                ".claude",
                ".codex",
                "Library/Keychains",
            ]
            .map(|k| home.join(k)),
        );
        denied.extend(
            [
                "credentials",
                "auth",
                "sessions",
                "webapp",
                "browser-profile",
                "profiles",
                "config.yaml",
                "auth.json",
                "auth.lock",
                "webhook_subscriptions.json",
                "google_token.json",
                "google_client_secret.json",
            ]
            .map(|k| profile.join(k)),
        );
        Self {
            enabled,
            policy,
            allowed,
            denied,
        }
    }
    pub fn validate(&self, path: &Path, now: SystemTime) -> Option<PathBuf> {
        if !self.enabled || !path.is_absolute() {
            return None;
        }
        let p = path.canonicalize().ok()?;
        let name = p.file_name()?.to_str()?.to_ascii_lowercase();
        if !p.is_file()
            || name.starts_with(".env")
            || name.ends_with(".env")
            || name.ends_with(".pem")
            || name.ends_with(".key")
            || matches!(
                name.as_str(),
                "credentials.json" | "auth.json" | ".netrc" | ".npmrc" | ".anthropic_oauth.json"
            )
        {
            return None;
        }
        if self
            .denied
            .iter()
            .any(|d| p.starts_with(d) || d.canonicalize().is_ok_and(|r| p.starts_with(r)))
        {
            return None;
        }
        if [
            "/etc", "/proc", "/sys", "/dev", "/boot", "/var/log", "/var/lib", "/var/run",
        ]
        .iter()
        .any(|r| p.starts_with(*r))
        {
            return None;
        }
        if self
            .allowed
            .iter()
            .any(|a| !a.is_symlink() && a.canonicalize().is_ok_and(|r| p.starts_with(r)))
        {
            return Some(p);
        }
        if p.starts_with("/root") {
            return None;
        }
        if !self.policy.strict {
            return Some(p);
        }
        let window = self
            .policy
            .trust_recent_seconds
            .trim()
            .parse::<f64>()
            .unwrap_or(600.);
        let age = now
            .duration_since(p.metadata().ok()?.modified().ok()?)
            .ok()?
            .as_secs_f64();
        (self.policy.trust_recent_files && window.is_finite() && window > 0. && age <= window)
            .then_some(p)
    }
}

fn inline_flags(event: &Value) -> Vec<Option<bool>> {
    let urls: Vec<_> = event["media_urls"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|v| v.as_str().unwrap_or("").to_owned())
        .collect();
    let flags: Vec<_> = event["media_text_inlined"]
        .as_array()
        .into_iter()
        .flatten()
        .map(Value::as_bool)
        .collect();
    pad_inline_flags(&urls, &flags)
}
pub fn merge_pending_message_event(
    existing: &mut Value,
    incoming: &Value,
    merge_text: bool,
) -> bool {
    if !existing.is_object() || !incoming.is_object() {
        return false;
    }
    if [
        "internal",
        "allow_gateway_control",
        "inherit_channel_pin",
        "metadata",
        "reply_to_message_id",
        "reply_to_text",
    ]
    .iter()
    .any(|k| existing[*k] != incoming[*k])
    {
        return false;
    }
    let a = &existing["source"];
    let b = &incoming["source"];
    if a["user_id"].is_null()
        || [
            "platform",
            "profile",
            "chat_id",
            "thread_id",
            "user_id",
            "user_id_alt",
            "scope_id",
        ]
        .iter()
        .any(|k| a[*k] != b[*k])
    {
        return false;
    }
    let photo = existing["message_type"] == "photo" || incoming["message_type"] == "photo";
    let media = [&*existing, incoming]
        .iter()
        .any(|e| e["media_urls"].as_array().is_some_and(|v| !v.is_empty()));
    let text_pair =
        merge_text && existing["message_type"] == "text" && incoming["message_type"] == "text";
    if !(media || photo || text_pair) {
        return false;
    }
    let old = existing["text"].as_str().unwrap_or("");
    let next = incoming["text"].as_str().unwrap_or("");
    let duplicate = (media || photo) && old.split("\n\n").any(|s| s.trim() == next.trim());
    let text = if duplicate || next.is_empty() {
        old.into()
    } else if old.is_empty() {
        next.into()
    } else {
        format!("{old}\n\n{next}")
    };
    existing["text"] = json!(text);
    if media || photo {
        let mut flags = inline_flags(existing);
        flags.extend(inline_flags(incoming));
        existing["media_text_inlined"] = json!(flags);
        for k in ["media_urls", "media_types", "media_filenames"] {
            let mut values = existing[k].as_array().cloned().unwrap_or_default();
            values.extend(incoming[k].as_array().into_iter().flatten().cloned());
            existing[k] = Value::Array(values);
        }
        if photo {
            existing["message_type"] = json!("photo");
        } else if existing["message_type"] == "text" {
            existing["message_type"] = incoming["message_type"].clone();
        }
    }
    true
}
pub fn should_send_media_as_audio(ext: &str) -> bool {
    AUDIO_EXTS.contains(&ext.trim_start_matches('.').to_ascii_lowercase().as_str())
}
pub fn wants_auto_tts(
    event: &Value,
    key: &str,
    generation: &Value,
    enabled: bool,
    text: &str,
    media: &[PathBuf],
    completed: &HashSet<String>,
) -> bool {
    enabled
        && event["message_type"] == "voice"
        && !text.is_empty()
        && event["voice_reply_consumed"] != true
        && !media.iter().any(|p| {
            p.extension()
                .and_then(|s| s.to_str())
                .is_some_and(should_send_media_as_audio)
        })
        && !streaming_tts_should_skip_whole_file(
            completed,
            Some(key),
            Some(generation),
            Some(event),
        )
}
pub fn prepare_tts_text(text: &str) -> String {
    stream_consumer_think::filter(text)
        .replace(['*', '_', '\x60', '#', '[', ']', '(', ')'], "")
        .trim()
        .into()
}
const SUBCHAT_ERRORS: [&str; 5] = [
    "message to edit not found",
    "message to reply not found",
    "thread not found",
    "topic_deleted",
    "message_id_invalid",
];
pub fn is_chat_level_not_found(error: &str) -> bool {
    let lower = error.to_ascii_lowercase();
    lower.contains("chat not found") && !SUBCHAT_ERRORS.iter().any(|s| lower.contains(*s))
}
pub fn classify_send_error(error: &str) -> &'static str {
    let blob = error.to_ascii_lowercase();
    let any = |words: &[&str]| words.iter().any(|p| blob.contains(*p));
    if any(&["message_too_long", "too long"]) {
        return "too_long";
    }
    if any(&[
        "can't parse entities",
        "cant parse entities",
        "can't find end",
        "unsupported start tag",
    ]) || blob.contains("entity") && blob.contains("parse")
        || blob.contains("bad request") && blob.contains("entit")
    {
        return "bad_format";
    }
    if any(&[
        "forbidden",
        "bot was blocked",
        "blocked by the user",
        "user is deactivated",
        "not enough rights",
        "have no rights",
        "not a member",
    ]) {
        return "forbidden";
    }
    if blob.contains("chat not found") || any(&SUBCHAT_ERRORS) {
        return "not_found";
    }
    if any(&["flood", "too many requests", "retry after", "rate limit"]) {
        return "rate_limited";
    }
    if any(&[
        "connecterror",
        "connectionerror",
        "connectionreset",
        "connectionrefused",
        "connecttimeout",
        "network",
        "broken pipe",
        "remotedisconnected",
        "eoferror",
    ]) {
        return "transient";
    }
    "unknown"
}
#[derive(Debug, PartialEq)]
pub enum Retry {
    Stop,
    Resume(String),
    Plain,
    After(f64),
}
pub fn retry_plan(result: &SendResult, attempt: usize) -> Retry {
    if result.success || result.permanent || result.uncertain || attempt >= 2 {
        return Retry::Stop;
    }
    if let Some(token) = result.resume_token.as_ref().filter(|s| !s.is_empty()) {
        return Retry::Resume(token.clone());
    }
    if !result.delivered_ids.is_empty()
        || result.delivered_text.is_some()
        || result.message_id.is_some()
    {
        return Retry::Stop;
    }
    match classify_send_error(result.error.as_deref().unwrap_or("")) {
        "rate_limited" => Retry::After(
            result
                .retry_after
                .filter(|n| *n > 0. && n.is_finite())
                .unwrap_or(30.),
        ),
        "transient" => Retry::After(2. * 2f64.powi(attempt as i32)),
        "bad_format" if attempt == 0 => Retry::Plain,
        _ => Retry::Stop,
    }
}

pub struct TextDebounce {
    pub event: Value,
    first: f64,
    last: f64,
}
impl TextDebounce {
    pub fn begin(event: Value, now: f64) -> Option<Self> {
        let text = event["text"].as_str()?.trim();
        if event["message_type"] != "text"
            || event["internal"] == true
            || text.is_empty()
            || text.starts_with('/')
            || !now.is_finite()
        {
            return None;
        }
        Some(Self {
            event,
            first: now,
            last: now,
        })
    }
    pub fn absorb(&mut self, other: Self) -> Result<(), Self> {
        if other.first < self.last
            || !merge_pending_message_event(&mut self.event, &other.event, true)
        {
            return Err(other);
        }
        self.last = other.last;
        Ok(())
    }
    pub fn remaining(&self, now: f64, delay: f64, hard_cap: f64) -> f64 {
        ((self.last + delay).min(self.first + hard_cap) - now).max(0.)
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("HOME", InputType::Text, None)]
};

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct CachedMedia {
        path: String,
        media_type: String,
        kind: String,
        display_name: String,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct ExtractedResponse {
        text_content: String,
        images: Vec<serde_json::Value>,
        media_files: Vec<serde_json::Value>,
        local_files: Vec<serde_json::Value>,
        force_document_attachments: bool,
        pre_extract: String,
        staging_failed: bool => false,
    }
}

pub const ORDERED_MEDIA_DELIVERY_EXTS: &[&str] = &[
    ".png", ".jpg", ".jpeg", ".gif", ".webp", ".bmp", ".tiff", ".svg", ".mp4", ".mov", ".avi",
    ".mkv", ".webm", ".3gp", ".mp3", ".m2a", ".wav", ".ogg", ".opus", ".m4a", ".flac", ".pdf",
    ".docx", ".doc", ".odt", ".rtf", ".txt", ".md", ".epub", ".xlsx", ".xls", ".ods", ".csv",
    ".tsv", ".json", ".xml", ".yaml", ".yml", ".kmz", ".kml", ".geojson", ".gpx", ".pptx", ".ppt",
    ".odp", ".key", ".zip", ".tar", ".gz", ".tgz", ".bz2", ".xz", ".7z", ".rar", ".apk", ".ipa",
    ".html", ".htm",
];

pub fn matches_truthy(value: &str) -> bool {
    matches!(value, "1" | "true" | "yes" | "on")
}

pub fn matches_video_exts(value: &str) -> bool {
    matches!(value, ".mp4" | ".mov" | ".avi" | ".mkv" | ".webm" | ".3gp")
}

pub fn matches_telegram_audio_attachment_exts(value: &str) -> bool {
    matches!(value, ".mp3" | ".m4a")
}

pub fn matches_image_exts(value: &str) -> bool {
    matches!(value, ".jpg" | ".jpeg" | ".png" | ".webp" | ".gif")
}

pub fn matches_media_kind_keys(value: &str) -> bool {
    matches!(value, "audio" | "video" | "file" | "image")
}

pub const ORDERED_IMAGE_URL_MARKERS: &[&str] = &[
    ".png",
    ".jpg",
    ".jpeg",
    ".gif",
    ".webp",
    "fal.media",
    "fal-cdn",
    "replicate.delivery",
];

crate::native::inputs::fields! {
    ConfigExtra {
        channel_prompts || {},
        channel_skill_bindings || [],
    }
    Extra {
        group_sessions_per_user => true,
        thread_sessions_per_user => false,
    }
    Msg {
        role,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        id => "",
        skill,
        skills,
    }
}

pub const POST_DELIVERY_CALLBACK_TIMEOUT_SECONDS: f64 = 30.0;
pub const HISTORY_MEDIA_LOOKUP_TIMEOUT_SECONDS: f64 = 5.0;
pub const HISTORY_MEDIA_LOOKUP_MAX_WORKERS: usize = 2;
pub const DEFAULT_BUSY_TEXT_DEBOUNCE_SECONDS: f64 = 0.35;
pub const DEFAULT_BUSY_TEXT_HARD_CAP_SECONDS: f64 = 1.0;
pub const MACOS_PROXY_TTL_SECONDS: f64 = 60.0;
pub const MEDIA_DELIVERY_TRUST_RECENT_DEFAULT_SECONDS: usize = 600;
pub const SEND_RETRY_INLINE_WAIT_CAP_SECS: f64 = 60.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Raw {
        partial_overflow,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Entry {
        skills_or_skill ["skills", "skill"],
    }
}

crate::native::inputs::assign! {
    Extra {
        set_is_bot ["is_bot"] => true,
        set_thread_id ["thread_id"],
    }
    Kwargs {
        set_stop_event ["stop_event"],
    }
    Metadata {
        set_direct_messages_topic_id ["direct_messages_topic_id"],
        set_slack_team_id ["slack_team_id"],
        set_telegram_dm_topic_reply_fallback ["telegram_dm_topic_reply_fallback"] => true,
        set_telegram_reply_to_message_id ["telegram_reply_to_message_id"],
    }
    NotifyMetadata {
        set_notify ["notify"] => true,
    }
}

crate::native::inputs::checks! {
    Msg {
        role_is_assistant ["role"] eq => "assistant",
    }
}
