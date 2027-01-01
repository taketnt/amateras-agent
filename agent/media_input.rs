//! Duration and context estimates for media already present in a request.
//! A text hint can affect the estimate only. No local path or URL is opened.
use regex_lite::Regex;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, VecDeque},
    sync::LazyLock,
};

pub const AUDIO_PART_TYPES: [&str; 2] = ["input_audio", "audio"];
const TOKENS_PER_SECOND: usize = 10;
const VIDEO_PREFIX: &str = "[Video frames from ";
static HINT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[(Audio|Video) attached at: (.+?) \| ([^\]\n]*)\]").unwrap());
static DURATION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:([0-9]+)m)?([0-9]+(?:\.[0-9]+)?)s$").unwrap());

fn text(part: &Value) -> Option<&str> {
    match part["type"].as_str() {
        Some("text" | "input_text") => part["text"].as_str(),
        _ => part.as_str(),
    }
}
fn audio(part: &Value) -> bool {
    part["type"]
        .as_str()
        .is_some_and(|s| AUDIO_PART_TYPES.contains(&s))
}
pub fn video_group_path(part: &Value) -> Option<&str> {
    let title = text(part)?.strip_prefix(VIDEO_PREFIX)?;
    Some(title.split(" | ").next()?.trim_end_matches(']')).filter(|v| !v.is_empty())
}
fn hint_seconds(label: &str) -> Option<f64> {
    let c = DURATION.captures(label.trim())?;
    let minutes = c
        .get(1)
        .map_or(Some(0.), |s| s.as_str().parse::<f64>().ok())?;
    let total = minutes * 60. + c[2].parse::<f64>().ok()?;
    total.is_finite().then_some(total)
}
#[derive(Default)]
struct Hints<'a> {
    clips: VecDeque<&'a str>,
    durations: HashMap<&'a str, f64>,
}
impl<'a> Hints<'a> {
    fn read(parts: &'a [Value]) -> Self {
        let mut h = Self::default();
        for s in parts
            .iter()
            .filter_map(text)
            .filter(|s| s.contains(" attached at: "))
        {
            for c in HINT.captures_iter(s) {
                let Some(path) = c.get(2).map(|m| m.as_str()) else {
                    continue;
                };
                if &c[1] == "Audio" {
                    h.clips.push_back(path);
                }
                if let Some(n) = hint_seconds(&c[3]) {
                    h.durations.insert(path, n);
                }
            }
        }
        h
    }
    fn paths(&mut self, parts: &'a [Value]) -> Vec<Option<&'a str>> {
        let mut group = None;
        let mut paths = Vec::new();
        for part in parts {
            if text(part).is_some() {
                group = video_group_path(part);
            } else if audio(part) {
                paths.push(group.or_else(|| self.clips.pop_front()));
            }
        }
        paths
    }
}
pub fn audio_part_paths(parts: &[Value]) -> Vec<Option<&str>> {
    Hints::read(parts).paths(parts)
}
fn payload(part: &Value) -> (&str, &str) {
    let raw = &part["input_audio"];
    if raw.is_object() {
        return (
            raw["data"].as_str().unwrap_or_default(),
            raw["format"].as_str().unwrap_or_default(),
        );
    }
    if let Some(url) = part["audio_url"].as_str() {
        return (
            url.split_once(',').map_or(url, |p| p.1),
            if url.starts_with("data:audio/wav") {
                "wav"
            } else {
                "mp3"
            },
        );
    }
    ("", "")
}
pub fn audio_payload_digest(part: &Value) -> String {
    let (data, _) = payload(part);
    let data = if data.is_empty() {
        part["file_id"].as_str().unwrap_or_default()
    } else {
        data
    };
    if data.is_empty() {
        String::new()
    } else {
        format!("{:x}", Sha256::digest(data.as_bytes()))
    }
}

/// Bounded per-host probe results. Never store the actual clips or annotate
/// request parts with private fields.
#[derive(Default)]
pub struct ClipDurations(VecDeque<(String, f64)>);
impl ClipDurations {
    pub fn remember(&mut self, part: &Value, seconds: f64) {
        if !seconds.is_finite() || seconds <= 0. {
            return;
        }
        let key = audio_payload_digest(part);
        if key.is_empty() {
            return;
        }
        self.0.retain(|(k, _)| k != &key);
        self.0.push_back((key, seconds));
        if self.0.len() > 256 {
            self.0.pop_front();
        }
    }
    pub fn known(&self, part: &Value) -> Option<f64> {
        if self.0.is_empty() {
            return None;
        }
        let key = audio_payload_digest(part);
        self.0.iter().find(|(k, _)| *k == key).map(|(_, s)| *s)
    }
    pub fn audio_parts_seconds(&self, parts: &[Value]) -> Vec<(usize, f64, bool)> {
        if !parts.iter().any(audio) {
            return vec![];
        }
        let mut hints = Hints::read(parts);
        let paths = hints.paths(parts);
        parts
            .iter()
            .enumerate()
            .filter(|(_, v)| audio(v))
            .zip(paths)
            .map(|((i, v), path)| {
                let known = self
                    .known(v)
                    .or_else(|| hints.durations.get(path?).copied());
                (
                    i,
                    known.unwrap_or_else(|| seconds_from_size(v)),
                    known.is_some(),
                )
            })
            .collect()
    }
    pub fn audio_context_tokens(&self, row: &Value) -> usize {
        let mut content = &row["content"];
        if content["_multimodal"] == true {
            content = &content["content"];
        }
        [content, &row["output"]]
            .into_iter()
            .filter_map(Value::as_array)
            .flat_map(|parts| self.audio_parts_seconds(parts))
            .map(|(_, s, _)| (s as usize).saturating_mul(TOKENS_PER_SECOND))
            .fold(0, usize::saturating_add)
    }
}
pub fn audio_context_tokens(row: &Value) -> usize {
    ClipDurations::default().audio_context_tokens(row)
}

fn mp3_rate(header: &[u8]) -> Option<usize> {
    let mut start = 0;
    if header.starts_with(b"ID3") && header.len() >= 10 {
        start = 10
            + header[6..10]
                .iter()
                .fold(0usize, |n, b| n * 128 + usize::from(b & 127));
    }
    for frame in header.get(start..)?.windows(4) {
        if frame[0] != 255 || frame[1] & 224 != 224 {
            continue;
        }
        let version = (frame[1] >> 3) & 3;
        let layer = (frame[1] >> 1) & 3;
        let index = frame[2] >> 4;
        if version == 1 || layer == 0 || matches!(index, 0 | 15) {
            continue;
        }
        let rates = match (version == 3, layer) {
            (true, 1) => [
                32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
            ],
            (true, 2) => [
                32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384,
            ],
            (true, 3) => [
                32, 64, 96, 128, 160, 192, 224, 256, 288, 320, 352, 384, 416, 448,
            ],
            (false, 3) => [
                32, 48, 56, 64, 80, 96, 112, 128, 144, 160, 176, 192, 224, 256,
            ],
            _ => [8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160],
        };
        return Some(rates[usize::from(index) - 1] * 125);
    }
    None
}
fn wav_rate(header: &[u8]) -> Option<usize> {
    if !header.starts_with(b"RIFF") || header.get(8..12)? != b"WAVE" {
        return None;
    }
    let rate = u32::from_le_bytes(header.get(28..32)?.try_into().ok()?) as usize;
    (rate > 0).then_some(rate)
}
fn estimated_rate(data: &str, format: &str) -> usize {
    let n = data.len().min(16384) / 4 * 4;
    let bytes = data
        .get(..n)
        .and_then(crate::session_rules::api_payloads::decode_base64)
        .unwrap_or_default();
    if format == "wav" {
        wav_rate(&bytes).unwrap_or(32000)
    } else {
        mp3_rate(&bytes).unwrap_or(8000)
    }
}
fn seconds_from_size(part: &Value) -> f64 {
    let (data, format) = payload(part);
    if data.is_empty() {
        return 0.;
    }
    ((data.len().saturating_mul(3) / 4) as f64 / estimated_rate(data, format) as f64).max(1.)
}

fn name(v: &Value) -> &str {
    v.as_str().unwrap_or_default().trim()
}
fn canonical(provider: &str) -> &str {
    provider.strip_prefix("custom:").unwrap_or(provider)
}
/// Resolve local capabilities only. The configured main model's setting
/// must not override a different model or a different provider.
pub fn lookup_supports(kind: &str, options: &Value) -> Option<bool> {
    use super::image_routing::capability_flag;
    let key = match kind {
        "audio" => "supports_audio",
        "video" => "supports_video",
        "vision" => "supports_vision",
        _ => return None,
    };
    let config = &options["config"];
    let main = &config["model"];
    let model = name(&options["model"]);
    let provider = name(&options["provider"]);
    let requested = name(&options["requested_provider"]);
    let configured = name(&main["provider"]);
    let read = |v: &Value| capability_flag(v.get(key).unwrap_or(&v[kind]));
    if (configured.is_empty()
        || [provider, requested]
            .iter()
            .any(|p| canonical(p).eq_ignore_ascii_case(canonical(configured))))
        && (name(&main["default"]).is_empty() || name(&main["default"]) == model)
    {
        if let Some(flag) = read(main) {
            return Some(flag);
        }
    }
    for source in [requested, provider].into_iter().filter(|v| !v.is_empty()) {
        for p in [source, canonical(source)] {
            if let Some(flag) = read(&config["providers"][p]["models"][model]) {
                return Some(flag);
            }
        }
    }
    for p in config["custom_providers"].as_array().into_iter().flatten() {
        if [provider, requested].iter().any(|s| {
            !s.is_empty() && canonical(s).eq_ignore_ascii_case(canonical(name(&p["name"])))
        }) {
            if let Some(flag) = read(&p["models"][model]) {
                return Some(flag);
            }
        }
    }
    capability_flag(&options[key]).or_else(|| read(&options["profile"]))
}
pub fn native_input(kind: &str, options: &Value) -> bool {
    let mode = name(&options["api_mode"]);
    if mode == "codex_app_server"
        || (kind == "audio" && !matches!(mode, "" | "chat_completions" | "codex_responses"))
    {
        return false;
    }
    let (key, cap) = match kind {
        "video" => ("video_input_mode", "vision"),
        "audio" => ("audio_input_mode", "audio"),
        _ => return false,
    };
    match name(&options["config"]["agent"][key])
        .to_ascii_lowercase()
        .as_str()
    {
        "native" => true,
        "text" => false,
        _ => lookup_supports(cap, options) == Some(true),
    }
}

crate::hermes_cli::config::readers! {
    Cfg {
        model,
        agent,
    }
    ModelCfg {
        default,
        provider,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct PreparedMedia {
        kind: String,
        path: String,
        parts: Vec<std::collections::BTreeMap<String, serde_json::Value>>,
        hint: String,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct Probe {
        duration: Option<f64>,
        has_video: bool,
        has_audio: bool,
    }
}

crate::native::failure::named! {
    MediaUnavailable: ["Exception"],
}

pub fn lookup_passthrough_formats(key: &str) -> Option<&'static str> {
    match key {
        ".wav" => Some("wav"),
        ".mp3" => Some("mp3"),
        _ => None,
    }
}

pub fn matches_valid_modes(value: &str) -> bool {
    matches!(value, "auto" | "native" | "text")
}

pub fn matches_video_extensions(value: &str) -> bool {
    matches!(
        value,
        ".mp4"
            | ".mov"
            | ".m4v"
            | ".mkv"
            | ".avi"
            | ".mpeg"
            | ".mpg"
            | ".3gp"
            | ".wmv"
            | ".flv"
            | ".webm"
    )
}

pub fn matches_ambiguous_extensions(value: &str) -> bool {
    matches!(value, ".webm" | ".mp4" | ".ogg" | ".3gp" | ".mkv")
}

pub fn matches_audio_extensions(value: &str) -> bool {
    matches!(
        value,
        ".wav"
            | ".mp3"
            | ".m4a"
            | ".aac"
            | ".ogg"
            | ".oga"
            | ".opus"
            | ".flac"
            | ".weba"
            | ".aiff"
            | ".aif"
            | ".amr"
    )
}

crate::native::patterns::compiled!(DURATION_PATTERN, r#"^(?:(\d+)m)?(\d+(?:\.\d+)?)s$"#);

crate::native::inputs::fields! {
    Msg {
        content,
        output,
    }
    Payload {
        data || "",
        format || "",
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Content {
        content,
        multimodal ["_multimodal"],
    }
    Data {
        format || {},
        streams,
    }
    Part {
        audio_url,
        file_id || "",
        image_url,
        input_audio,
        text || "",
        type_field ["type"],
    }
}

pub const MAX_AUDIO_SECONDS: usize = 20 * 60;
pub const MAX_INLINE_AUDIO_BYTES: usize = 36 * 1024 * 1024;
pub const MAX_FRAMES: usize = 32;
pub const MAX_FPS: f64 = 2.0;
pub const FFMPEG_TIMEOUT: f64 = 120.0;
pub const AUDIO_CONTEXT_TOKENS_PER_SECOND: usize = 10;
pub const CACHE_SIZE: usize = 256;

crate::native::inputs::fields! {
    @module runtime_inputs;
    ModelCfg {
        default_field ["default"] || "",
        provider || "",
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        agent,
        model,
    }
    Image {
        url,
    }
}

crate::native::inputs::normalized! {
    ModelCfg {
        default_field_strip ["default"] trim true true => "",
    }
}

#[cfg(test)]
mod provider_media_tests {
    use super::*;
    use serde_json::json;
    fn audio_data(size: usize, format: &str) -> Value {
        json!({"type":"input_audio","input_audio":{"format":format,"data":"A".repeat(size)}})
    }
    #[test]
    fn wav_rate_checks_container_and_header() {
        let mut header = [0; 32];
        header[..4].copy_from_slice(b"RIFF");
        header[8..12].copy_from_slice(b"WAVE");
        for n in [0u32, 8000, 32000, 44100, 96000, 192000, u32::MAX] {
            header[28..].copy_from_slice(&n.to_le_bytes());
            assert_eq!(wav_rate(&header), (n != 0).then_some(n as usize));
        }
        for len in 0..32 {
            assert_eq!(wav_rate(&header[..len]), None)
        }
        for i in [0, 3, 8, 11] {
            let mut invalid = header;
            invalid[i] = 0;
            assert_eq!(wav_rate(&invalid), None);
        }
    }
    #[test]
    fn mp3_header_tables() {
        for (version, layer, lo, hi) in [
            (3, 1, 32, 320),
            (3, 2, 32, 384),
            (3, 3, 32, 448),
            (2, 1, 8, 160),
            (2, 2, 8, 160),
            (2, 3, 32, 256),
            (0, 3, 32, 256),
        ] {
            for (index, expected) in [(1, lo), (14, hi)] {
                let h = [255, 224 | (version << 3) | (layer << 1), index << 4, 0];
                assert_eq!(mp3_rate(&h), Some(expected * 125), "{h:?}");
            }
        }
        for second in [0, 224, 232, 234, 236, 238, 248] {
            assert_eq!(mp3_rate(&[255, second, 144, 0]), None);
        }
        for third in [0, 15, 240, 255] {
            assert_eq!(mp3_rate(&[255, 251, third, 0]), None)
        }
    }
    #[test]
    fn id3_tag_is_skipped() {
        let mut h = b"ID3\x04\x00\x00\x00\x00\x00\x04\xff\xfb\x10\x00\xff\xfb\x90\x00".to_vec();
        assert_eq!(mp3_rate(&h), Some(16000));
        h[6] = 0x7f;
        assert_eq!(mp3_rate(&h), None);
        h[6] = 0;
        h[9] = 0;
        assert_eq!(mp3_rate(&h), Some(4000));
    }
    #[test]
    fn bounded_header_read_with_fallback() {
        assert_eq!(estimated_rate("//uQAA==", "mp3"), 16000);
        assert_eq!(
            estimated_rate(&format!("{}//uQAA==", "A".repeat(16384)), "mp3"),
            8000
        );
        for v in ["", "not base64", "🙂é", "Δ", "日".repeat(6000).as_str()] {
            assert_eq!(estimated_rate(v, "wav"), 32000);
            assert_eq!(estimated_rate(v, "mp3"), 8000);
        }
    }
    #[test]
    fn payload_size_and_missing_clips() {
        for (n, fmt, cost) in [
            (0, "wav", 0),
            (4, "mp3", 10),
            (128000, "wav", 30),
            (128000, "mp3", 120),
            (96000, "mp3", 90),
        ] {
            let p = audio_data(n, fmt);
            assert_eq!(audio_context_tokens(&json!({"content":[p]})), cost);
            let p = json!({"type":"audio","audio_url":format!("data:audio/{fmt};base64,{}","A".repeat(n))});
            assert_eq!(audio_context_tokens(&json!({"output":[p]})), cost);
        }
        for raw in [
            Value::Null,
            json!({}),
            json!({"type":"audio","file_id":"uploaded"}),
            json!({"type":"text","input_audio":{"data":"abc"}}),
        ] {
            assert_eq!(audio_context_tokens(&json!({"content":[raw]})), 0);
        }
    }
    #[test]
    fn elapsed_labels() {
        for (label, expect) in [
            ("0s", 0.),
            (" 3.1s ", 3.1),
            ("8m00s", 480.),
            ("1m12.75s", 72.75),
        ] {
            assert_eq!(hint_seconds(label), Some(expect));
        }
        for label in [
            "",
            "length unknown",
            "-4s",
            "NaNs",
            "inf",
            "2m",
            "1h10s",
            "5 s",
            "2 seconds",
            "3s junk",
            "1.5m5s",
        ] {
            assert_eq!(hint_seconds(label), None);
        }
    }
    #[test]
    fn clips_follow_group_labels_without_opening_paths() {
        let v = audio_data(24, "wav");
        let parts = vec![
            json!("[Audio attached at: first | 3.1s] [Audio attached at: second | 8m00s]"),
            json!({"type":"text","text":"[Video attached at: movie.mp4 | 12s]"}),
            v.clone(),
            json!({"type":"input_text","text":"[Video frames from movie.mp4 | 2fps]"}),
            json!({"type":"image_url","image_url":"placeholder"}),
            v.clone(),
            json!("more"),
            v.clone(),
            v,
        ];
        assert_eq!(
            audio_part_paths(&parts),
            [Some("first"), Some("movie.mp4"), Some("second"), None]
        );
        assert_eq!(
            ClipDurations::default().audio_parts_seconds(&parts),
            [
                (2, 3.1, true),
                (5, 12., true),
                (7, 480., true),
                (8, 1., false)
            ]
        );
        assert_eq!(audio_context_tokens(&json!({"content":parts})), 4960);
    }
    #[test]
    fn exact_clip_probe_overrides_hints_only_for_matching_payload() {
        let first = audio_data(1024, "wav");
        let mut second = first.clone();
        second["input_audio"]["data"] = json!(format!("{}B{}", "A".repeat(512), "A".repeat(511)));
        let mut cache = ClipDurations::default();
        cache.remember(&first, 8.75);
        assert_ne!(audio_payload_digest(&first), audio_payload_digest(&second));
        assert_eq!(cache.known(&first), Some(8.75));
        assert_eq!(cache.known(&second), None);
        let row = json!({"content":{"_multimodal":true,"content":["[Audio attached at: a | 5s]",first]},"output":[second]});
        assert_eq!(cache.audio_context_tokens(&row), 90);
        assert_eq!(audio_context_tokens(&row), 60);
        assert!(row["content"]["content"][1].get("duration").is_none());
    }
    #[test]
    fn only_positive_finite_known_lengths_are_cached() {
        let mut cache = ClipDurations::default();
        for n in [0., -1., f64::NAN, f64::INFINITY] {
            cache.remember(&audio_data(4, "wav"), n);
        }
        cache.remember(&Value::Null, 100.);
        assert!(cache.0.is_empty());
        for i in 0..257 {
            cache.remember(&json!({"type":"audio","file_id":i.to_string()}), 1.);
        }
        assert_eq!(cache.0.len(), 256);
        let clip = |i: u32| json!({"type":"audio","file_id":i.to_string()});
        assert_eq!(cache.known(&clip(0)), None);
        cache.remember(&clip(1), 4.99);
        cache.remember(&clip(257), 1.);
        assert_eq!(cache.known(&clip(1)), Some(4.99));
        assert_eq!(cache.known(&clip(2)), None);
    }
}
