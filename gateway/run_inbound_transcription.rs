//! Speech receipt processing and one-use transcript hand-off. No speech engine or sender.
use super::run_inbound_media::{audio_marker, unavailable_attachment};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet, VecDeque};
pub const GATE_TRANSCRIPTS_MAX: usize = 32;
pub type ClipDigest = [u8; 32];
pub fn clip_digest(approved_audio: &[u8]) -> ClipDigest {
    Sha256::digest(approved_audio).into()
}
pub struct AudioClip {
    pub path: String,
    pub digest: Option<ClipDigest>,
    pub visible: Option<String>,
    pub duration: Option<String>,
}
pub fn dedupe_audio_paths(clips: &[AudioClip]) -> Vec<&AudioClip> {
    let mut paths = HashSet::new();
    let mut digests = HashSet::new();
    clips
        .iter()
        .filter(|c| paths.insert(&c.path) && c.digest.is_none_or(|d| digests.insert(d)))
        .collect()
}
pub fn stt_enabled_for_turn(config: &Value) -> bool {
    config.get("stt_enabled").is_none_or(|v| v == true)
}
pub fn pending_event_audio_paths(event: &Value) -> Vec<String> {
    let kind = event["message_type"]
        .as_str()
        .unwrap_or("")
        .to_ascii_lowercase();
    if matches!(kind.as_str(), "audio" | "document") {
        return vec![];
    }
    event["media_urls"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .filter_map(|(i, url)| {
            let mime = event["media_types"][i]
                .as_str()
                .unwrap_or("")
                .to_ascii_lowercase();
            let stt = mime.starts_with("audio/")
                || (kind == "voice" && matches!(mime.as_str(), "" | "application/octet-stream"));
            url.as_str()
                .filter(|s| stt && !s.is_empty())
                .map(str::to_owned)
        })
        .collect()
}
pub fn busy_interrupt_text(
    event: &Value,
    placeholder: &str,
    visible: impl Fn(&str) -> bool,
) -> String {
    let mut text = event["text"]
        .as_str()
        .filter(|v| !v.is_empty())
        .unwrap_or(placeholder)
        .to_owned();
    for path in event["media_urls"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        if !visible(path) {
            text = unavailable_attachment(&text, path)
        }
    }
    text
}
type GateKey = (String, ClipDigest);
type EchoKey = (String, String, String, String, ClipDigest);
fn identifier(v: &Value) -> Option<String> {
    match v {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}
fn echo_key(profile: &str, event: &Value, digest: ClipDigest) -> Option<EchoKey> {
    if profile.is_empty() {
        return None;
    }
    let source = &event["source"];
    Some((
        profile.into(),
        identifier(&source["platform"])?,
        identifier(&source["chat_id"])?,
        identifier(&event["message_id"])?,
        digest,
    ))
}
fn put<K: Eq, V>(queue: &mut VecDeque<(K, V)>, key: K, value: V) {
    if let Some(entry) = queue.iter_mut().find(|p| p.0 == key) {
        entry.1 = value;
        return;
    }
    queue.push_back((key, value));
    if queue.len() > GATE_TRANSCRIPTS_MAX {
        queue.pop_front();
    }
}
fn take<K: Eq, V>(queue: &mut VecDeque<(K, V)>, key: &K) -> Option<V> {
    let index = queue.iter().position(|v| &v.0 == key)?;
    queue.remove(index).map(|v| v.1)
}
#[derive(Default)]
pub struct TranscriptCache {
    gate: VecDeque<(GateKey, String)>,
    handoff: VecDeque<(EchoKey, (String, bool))>,
}
impl TranscriptCache {
    pub fn remember_gate_transcript(
        &mut self,
        profile: &str,
        digest: ClipDigest,
        transcript: String,
    ) {
        if !profile.is_empty() && !transcript.trim().is_empty() {
            put(&mut self.gate, (profile.into(), digest), transcript)
        }
    }
    pub fn take_gate_transcript(&mut self, profile: &str, digest: ClipDigest) -> Option<String> {
        take(&mut self.gate, &(profile.into(), digest))
    }
    pub fn hand_prepared_voice_to_turn(
        &mut self,
        profile: &str,
        event: &Value,
        clips: &[AudioClip],
    ) {
        let shown = event["_gateway_pending_stt_shown"].as_array();
        let memo = event["_gateway_pending_stt_clips"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|v| v["transcript"].is_string());
        for (index, entry) in memo.enumerate() {
            let Some(clip) = clips.iter().find(|c| entry["path"] == c.path) else {
                continue;
            };
            let Some(digest) = clip.digest else { continue };
            if entry["profile"] != profile || entry["digest"] != json!(digest) {
                continue;
            }
            let Some(key) = echo_key(profile, event, digest) else {
                continue;
            };
            let already = shown.is_some_and(|a| a.iter().any(|v| v.as_u64() == Some(index as u64)));
            put(
                &mut self.handoff,
                key,
                (
                    entry["transcript"].as_str().unwrap_or_default().into(),
                    already,
                ),
            )
        }
    }
    pub fn take_handed_off_clips(
        &mut self,
        profile: &str,
        event: &Value,
        clips: &[AudioClip],
    ) -> HashMap<String, (String, bool)> {
        let mut result = HashMap::new();
        for c in clips {
            if let Some(key) = c.digest.and_then(|d| echo_key(profile, event, d)) {
                if let Some(record) = take(&mut self.handoff, &key) {
                    result.insert(c.path.clone(), record);
                }
            }
        }
        result
    }
}
pub fn prepend_media_prefix(prefix: &str, text: &str) -> String {
    if prefix.is_empty() {
        return text.into();
    }
    if text.is_empty() || text.trim() == "(The user sent a message with no text content)" {
        return prefix.into();
    }
    format!("{prefix}\n\n{text}")
}
pub fn transcript_note(transcript: &str, clip: &AudioClip) -> String {
    audio_marker(Some(transcript), clip.visible.as_deref())
}
/// Consume already supplied results. An absent primary or fallback is never requested here.
pub fn transcribe_one_clip(
    clip: &AudioClip,
    primary: &Value,
    local: &Value,
) -> (Option<String>, String) {
    let result = if primary["success"] == true {
        primary
    } else {
        local
    };
    if result["success"] != true {
        return (None, audio_marker(None, clip.visible.as_deref()));
    }
    let text = result["transcript"].as_str().unwrap_or_default();
    if text.trim().is_empty() {
        return (None,"[The user sent a voice message but it came through empty or inaudible — speech-to-text returned no words. Do not guess at the content; ask the user to resend or type it out.]".into());
    }
    (Some(text.into()), transcript_note(text, clip))
}
pub struct SpeechInput<'a> {
    pub profile: &'a str,
    pub enabled: bool,
    pub clips: &'a [AudioClip],
    pub receipts: &'a HashMap<String, (Value, Value)>,
}
pub fn transcribe_pending_audio_event_once(
    cache: &mut TranscriptCache,
    event: &mut Value,
    input: &SpeechInput<'_>,
    text: Option<&str>,
) -> (String, Vec<String>) {
    let user = text
        .or_else(|| event["text"].as_str())
        .unwrap_or_default()
        .to_owned();
    let paths = pending_event_audio_paths(event);
    if paths.is_empty() {
        return (user, vec![]);
    }
    let clips = dedupe_audio_paths(input.clips)
        .into_iter()
        .filter(|c| paths.contains(&c.path))
        .collect::<Vec<_>>();
    let identity = json!([
        input.profile,
        input.enabled,
        user,
        paths,
        event["message_id"],
        event["source"]["platform"],
        event["source"]["chat_id"],
        clips
            .iter()
            .map(|c| (
                &c.path,
                c.digest,
                &c.visible,
                input.receipts.contains_key(&c.path)
            ))
            .collect::<Vec<_>>()
    ]);
    if event["_gateway_pending_stt_identity"] == identity {
        if let Some(s) = event["_gateway_pending_stt_text"].as_str() {
            let tx = event["_gateway_pending_stt_transcripts"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect();
            return (s.into(), tx);
        }
    }
    let old = event["_gateway_pending_stt_clips"].as_array();
    let prior_shown = event["_gateway_pending_stt_shown"].as_array();
    let mut memo = vec![];
    let mut transcripts = vec![];
    let mut notes = vec![];
    let mut shown = vec![];
    for clip in clips {
        if !input.enabled {
            let suffix = clip
                .duration
                .as_deref()
                .map(|d| format!(" (duration: {d})"))
                .unwrap_or_default();
            notes.push(format!(
                "[The user sent a voice message: {}{suffix}]",
                clip.visible
                    .as_deref()
                    .unwrap_or("unavailable in this sandbox")
            ));
            continue;
        }
        let prev = old
            .into_iter()
            .flatten()
            .filter(|v| v["transcript"].is_string())
            .enumerate()
            .find(|(_, v)| {
                v["path"] == clip.path
                    && v["digest"] == json!(clip.digest)
                    && v["profile"] == input.profile
            });
        let reused = prev
            .map(|(i, v)| {
                (
                    v["transcript"].as_str().unwrap_or_default().to_owned(),
                    prior_shown.is_some_and(|a| a.contains(&json!(i))),
                )
            })
            .or_else(|| {
                clip.digest
                    .and_then(|d| echo_key(input.profile, event, d))
                    .and_then(|key| take(&mut cache.handoff, &key))
            })
            .or_else(|| {
                clip.digest
                    .and_then(|d| cache.take_gate_transcript(input.profile, d))
                    .map(|s| (s, false))
            });
        let (tx, note) = if let Some((tx, was_shown)) = reused {
            if was_shown {
                shown.push(transcripts.len())
            }
            let note = transcript_note(&tx, clip);
            (Some(tx), note)
        } else if let Some((primary, local)) = input.receipts.get(&clip.path) {
            transcribe_one_clip(clip, primary, local)
        } else {
            (None, audio_marker(None, clip.visible.as_deref()))
        };
        memo.push(json!({"path":clip.path,"digest":clip.digest,"profile":input.profile,"transcript":tx,"note":note}));
        if let Some(s) = tx {
            transcripts.push(s)
        }
        notes.push(note)
    }
    let enriched = prepend_media_prefix(&notes.join("\n\n"), &user);
    event["_gateway_pending_stt_identity"] = identity;
    event["_gateway_pending_stt_text"] = json!(enriched);
    event["_gateway_pending_stt_clips"] = json!(memo);
    event["_gateway_pending_stt_transcripts"] = json!(transcripts);
    event["_gateway_pending_stt_shown"] = json!(shown);
    event["_gateway_pending_stt_echoed"] = json!(0);
    (enriched, transcripts)
}
/// Claim once before the host considers sending. Mark shown only on a successful receipt.
pub fn echo_pending_stt_transcripts_once(
    event: &mut Value,
    authorized: bool,
) -> Vec<(usize, String)> {
    if !authorized {
        return vec![];
    }
    let start = event["_gateway_pending_stt_echoed"].as_u64().unwrap_or(0) as usize;
    let shown = event["_gateway_pending_stt_shown"].as_array();
    let Some(tx) = event["_gateway_pending_stt_transcripts"].as_array() else {
        return vec![];
    };
    let out = tx
        .iter()
        .enumerate()
        .skip(start)
        .filter(|(i, _)| !shown.is_some_and(|v| v.contains(&json!(i))))
        .filter_map(|(i, v)| Some((i, v.as_str()?.to_owned())))
        .collect();
    let count = tx.len().max(start);
    event["_gateway_pending_stt_echoed"] = json!(count);
    out
}
pub fn mark_echo_shown(event: &mut Value, index: usize, expected: &str) {
    if event["_gateway_pending_stt_transcripts"][index] != expected {
        return;
    }
    if let Some(shown) = event["_gateway_pending_stt_shown"].as_array_mut() {
        if !shown.contains(&json!(index)) {
            shown.push(json!(index))
        }
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        error => "unknown error",
        success,
    }
}

crate::native::inputs::required! {
    Result {
        success,
        transcript,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Fallback {
        success,
    }
}

crate::native::inputs::checks! {
    Fallback {
        has_success ["success"] truthy,
    }
    Result {
        has_success ["success"] truthy,
    }
}
