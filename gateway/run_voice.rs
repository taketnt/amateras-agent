//! Profile-scoped voice preferences and delivery eligibility. No voice service is started here.
use super::{media_repair::tool_name_by_call_id, platform_registry::core_ships_platform};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, VecDeque},
    time::{Duration, Instant},
};
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum VoiceMode {
    Off,
    VoiceOnly,
    All,
}
impl VoiceMode {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "off" => Some(Self::Off),
            "voice_only" => Some(Self::VoiceOnly),
            "all" => Some(Self::All),
            _ => None,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::VoiceOnly => "voice_only",
            Self::All => "all",
        }
    }
}
pub fn voice_key(platform: &str, chat: &str, profile: &str) -> String {
    match profile.trim() {
        "" | "default" => format!("{platform}:{chat}"),
        p => format!("{p}:{platform}:{chat}"),
    }
}
fn legacy(key: &str) -> bool {
    let mut parts = key.splitn(3, ':');
    let first = parts.next().unwrap_or("");
    let second = parts.next().unwrap_or("");
    !(core_ships_platform(first) || (parts.next().is_some() && core_ships_platform(second)))
}
#[derive(Default)]
pub struct VoiceModes(BTreeMap<String, VoiceMode>);
pub fn load_voice_modes(raw: &str) -> VoiceModes {
    let mut out = VoiceModes::default();
    let Ok(Value::Object(data)) = serde_json::from_str(raw.trim_start_matches('\u{feff}')) else {
        return out;
    };
    for (key, value) in data {
        let Some(mode) = value.as_str().and_then(VoiceMode::parse) else {
            continue;
        };
        if !key.is_empty() && (key.contains(':') || mode == VoiceMode::Off) {
            out.0.insert(key, mode);
        }
    }
    out
}
impl VoiceModes {
    pub fn save_voice_modes(&self) -> String {
        let values: BTreeMap<_, _> = self.0.iter().map(|(k, v)| (k, v.as_str())).collect();
        json!(values).to_string()
    }
    pub fn apply_voice_mode(
        &mut self,
        platform: &str,
        chat: &str,
        profile: &str,
        mode: VoiceMode,
    ) -> bool {
        if !core_ships_platform(platform)
            || chat.trim().is_empty()
            || profile.contains(':')
            || matches!(platform, "a2a" | "api_server")
        {
            return false;
        }
        self.0.insert(voice_key(platform, chat, profile), mode);
        true
    }
    pub fn sync_voice_mode_state_to_adapter(
        &self,
        platform: &str,
        profile: &str,
        owner_config: &Value,
    ) -> AdapterVoice {
        let mut adapter = AdapterVoice::default();
        if !core_ships_platform(platform)
            || matches!(platform, "a2a" | "api_server")
            || profile.contains(':')
        {
            return adapter;
        }
        let cfg = &owner_config["voice"];
        adapter.default_enabled = cfg["auto_tts"] == true;
        adapter.only_voice = cfg["auto_tts_mode"]
            .as_str()
            .is_some_and(|m| m.trim().eq_ignore_ascii_case("voice_only"));
        let prefix = voice_key(platform, "", profile);
        for (key, mode) in &self.0 {
            if let Some(chat) = key.strip_prefix(&prefix) {
                if *mode == VoiceMode::Off {
                    adapter.disabled.insert(chat.into());
                } else {
                    adapter.enabled.insert(chat.into(), *mode);
                }
            } else if prefix == format!("{platform}:")
                && *mode == VoiceMode::Off
                && legacy(key)
                && !self.0.contains_key(&format!("{prefix}{key}"))
            {
                adapter.disabled.insert(key.clone());
            }
        }
        adapter
    }
}
#[derive(Default)]
pub struct AdapterVoice {
    pub default_enabled: bool,
    pub only_voice: bool,
    pub enabled: BTreeMap<String, VoiceMode>,
    pub disabled: BTreeSet<String>,
}
impl AdapterVoice {
    pub fn reply_will_be_spoken(
        &self,
        source: &Value,
        message_type: &str,
        supervisor_owns: bool,
    ) -> bool {
        let Some(platform) = source["platform"].as_str() else {
            return false;
        };
        let Some(chat) = source["chat_id"].as_str().filter(|v| !v.is_empty()) else {
            return false;
        };
        if supervisor_owns
            || self.disabled.contains(chat)
            || !matches!(platform, "slack" | "teams" | "google_chat" | "line")
        {
            return false;
        }
        let voice = message_type.eq_ignore_ascii_case("voice");
        match self.enabled.get(chat) {
            Some(VoiceMode::All) => true,
            Some(VoiceMode::Off) => false,
            Some(VoiceMode::VoiceOnly) => voice,
            None => self.default_enabled && (!self.only_voice || voice),
        }
    }
    pub fn should_send_voice_reply(
        &self,
        event: &Value,
        response: &str,
        messages: &[Value],
        already_sent: bool,
        supervisor_owns: bool,
    ) -> bool {
        let kind = event["message_type"].as_str().unwrap_or("");
        if response.is_empty()
            || response.starts_with("Error:")
            || !self.reply_will_be_spoken(&event["source"], kind, supervisor_owns)
        {
            return false;
        }
        if kind.eq_ignore_ascii_case("voice") && !already_sent {
            return false;
        }
        let start = messages
            .iter()
            .rposition(|m| m["role"] == "user")
            .unwrap_or(0);
        !tool_name_by_call_id(&messages[start..])
            .values()
            .any(|s| matches!(s.as_str(), "text_to_speech" | "text_to_speech_tool"))
    }
}
pub fn should_echo_stt_transcripts(config: &Value) -> bool {
    config.get("stt_echo_transcripts").is_none_or(|v| v == true)
}
/// Only host-approved regular files already produced for this chat are eligible.
pub fn voice_reply_plan(
    event: &Value,
    receipt: &Value,
    reply_anchor: Option<&str>,
    approved_file: impl Fn(&str) -> bool,
) -> Vec<Value> {
    let source = &event["source"];
    if receipt["success"] != true
        || !matches!(
            source["platform"].as_str(),
            Some("slack" | "teams" | "google_chat" | "line")
        )
        || source["chat_id"].as_str().is_none_or(str::is_empty)
    {
        return vec![];
    }
    let files = receipt["file_paths"]
        .as_array()
        .filter(|v| !v.is_empty())
        .map(Vec::as_slice)
        .unwrap_or_else(|| std::slice::from_ref(&receipt["file_path"]));
    files.iter().filter_map(Value::as_str).filter(|p|!p.is_empty()&&approved_file(p)).map(|p|json!({
        "chat_id":source["chat_id"],"audio_path":p,"reply_to":reply_anchor,"metadata":{"notify":true,"thread_id":source["thread_id"]}
    })).collect()
}
#[derive(Default)]
pub struct RecentVoice(HashMap<(String, String), VecDeque<(Instant, String)>>);
fn near_match(left: &str, right: &str) -> bool {
    if left == right {
        return true;
    }
    let (n, m) = (left.chars().count(), right.chars().count());
    if n.min(m) < 16 || n.max(m) > 1024 || n.abs_diff(m) * 20 > n + m {
        return false;
    }
    let a: Vec<_> = left.chars().collect();
    let b: Vec<_> = right.chars().collect();
    let mut spans = vec![(0, n, 0, m)];
    let mut total = 0;
    while let Some((a0, a1, b0, b1)) = spans.pop() {
        let mut best = (0, 0, 0);
        let mut row = vec![0; b1 - b0 + 1];
        for (i, left) in a.iter().enumerate().take(a1).skip(a0) {
            let mut prev = 0;
            for (j, right) in b.iter().enumerate().take(b1).skip(b0) {
                let k = j - b0 + 1;
                let len = if left == right { prev + 1 } else { 0 };
                prev = row[k];
                row[k] = len;
                if len > best.2 {
                    best = (i + 1 - len, j + 1 - len, len)
                }
            }
        }
        let (i, j, len) = best;
        if len == 0 {
            continue;
        }
        total += len;
        if i > a0 && j > b0 {
            spans.push((a0, i, b0, j))
        }
        if i + len < a1 && j + len < b1 {
            spans.push((i + len, a1, j + len, b1))
        }
    }
    40 * total >= 19 * (n + m)
}
impl RecentVoice {
    pub fn is_duplicate_voice_transcript(
        &mut self,
        binding: &str,
        user: &str,
        transcript: &str,
        now: Instant,
    ) -> bool {
        let text: String = transcript
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
            .chars()
            .filter(|c| c.is_alphanumeric() || *c == '_' || c.is_whitespace())
            .collect();
        if text.is_empty() || binding.is_empty() || user.is_empty() {
            return false;
        }
        self.0.retain(|_, rows| {
            rows.retain(|(t, _)| now.saturating_duration_since(*t) <= Duration::from_secs(12));
            !rows.is_empty()
        });
        let rows = self.0.entry((binding.into(), user.into())).or_default();
        if rows.iter().any(|(_, prior)| near_match(prior, &text)) {
            return true;
        }
        rows.push_back((now, text));
        if rows.len() > 5 {
            rows.pop_front();
        }
        false
    }
}
