//! Plan a voice reply in the same authorized profile as the text turn.
use super::base::{prepare_tts_text, thread_metadata_for_source};
use crate::gateway::{slash_commands::supported, stream_consumer_redact::redact_to_fixpoint};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

pub struct SpeechRequest {
    pub profile: String,
    pub text: String,
    pub output_path: PathBuf,
}
pub fn prepare(
    source: &Value,
    text: &str,
    available: bool,
    output_dir: &Path,
    nonce: &str,
    opus: bool,
) -> Result<Option<SpeechRequest>, &'static str> {
    if !source["platform"].as_str().is_some_and(supported) {
        return Err("unsupported platform");
    }
    if !available {
        return Err("no text-to-speech provider is available");
    }
    let speech = prepare_tts_text(text);
    if speech.is_empty() {
        return Ok(None);
    }
    if nonce.len() < 12
        || !nonce.bytes().all(|c| c.is_ascii_hexdigit())
        || !output_dir.is_absolute()
    {
        return Err("invalid audio destination");
    }
    let ext = if opus { "ogg" } else { "mp3" };
    let output_path = output_dir
        .join("amateras_voice")
        .join(format!("tts_reply_{}.{ext}", &nonce[..12]));
    Ok(Some(SpeechRequest {
        profile: source["profile"].as_str().unwrap_or_default().into(),
        text: speech,
        output_path,
    }))
}
pub fn audio_files(
    result: &Value,
    allowed: impl Fn(&Path) -> bool,
) -> Result<Vec<PathBuf>, String> {
    if result["success"] == false {
        return Err(result["error"]
            .as_str()
            .unwrap_or("unknown tool error")
            .to_owned());
    }
    let items = result["file_paths"]
        .as_array()
        .filter(|a| !a.is_empty())
        .map(Vec::as_slice)
        .unwrap_or_else(|| std::slice::from_ref(&result["file_path"]));
    let paths: Vec<_> = items
        .iter()
        .filter_map(Value::as_str)
        .map(Path::new)
        .filter(|p| p.is_absolute())
        .filter_map(|p| p.canonicalize().ok())
        .filter(|p| allowed(p) && p.is_file())
        .collect();
    if paths.is_empty() {
        return Err("the speech engine wrote no audio file".into());
    }
    Ok(paths)
}
type Key = (String, String, String);
fn key(source: &Value) -> Option<Key> {
    let platform = source["platform"].as_str().filter(|p| supported(p))?;
    let id = source["chat_id"].as_str().filter(|s| !s.is_empty())?;
    Some((
        source["profile"].as_str().unwrap_or_default().into(),
        platform.into(),
        id.into(),
    ))
}
#[derive(Default)]
pub struct VoiceFailures(HashSet<Key>);
impl VoiceFailures {
    pub fn report(
        &mut self,
        source: &Value,
        error: Option<&str>,
        redact: &dyn Fn(&str) -> String,
    ) -> Option<Value> {
        let k = key(source)?;
        let Some(reason) = error else {
            self.0.remove(&k);
            return None;
        };
        if !self.0.insert(k) {
            return None;
        }
        let clean = reason.split_whitespace().collect::<Vec<_>>().join(" ");
        let masked: String = redact_to_fixpoint(&clean, redact)
            .chars()
            .take(300)
            .collect();
        let mut meta = thread_metadata_for_source(source);
        meta["_interim_send"] = json!(true);
        Some(
            json!({"key":"gateway.voice.reply_failed","error":masked,"metadata":meta,
            "platform":source["platform"],"chat_id":source["chat_id"]}),
        )
    }
    pub fn settle(&mut self, source: &Value, delivered: bool) {
        if !delivered {
            if let Some(k) = key(source) {
                self.0.remove(&k);
            }
        }
    }
}
