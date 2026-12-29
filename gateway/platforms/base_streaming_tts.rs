use serde_json::Value;
use std::collections::HashSet;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AudioFormat {
    pub sample_rate: u32,
    pub channels: u16,
    pub sample_width: u16,
}
impl Default for AudioFormat {
    fn default() -> Self {
        Self {
            sample_rate: 24000,
            channels: 1,
            sample_width: 2,
        }
    }
}
#[derive(Default)]
pub struct StreamingTtsHandle {
    pub chat_id: String,
    pub audio_format: AudioFormat,
    pub audible: bool,
    pub aborted: bool,
}
impl StreamingTtsHandle {
    pub fn abort(&mut self) {
        self.aborted = true;
    }
    pub fn accepts(&self, chunk: &[u8]) -> bool {
        let frame =
            usize::from(self.audio_format.channels) * usize::from(self.audio_format.sample_width);
        !self.aborted && !chunk.is_empty() && frame > 0 && chunk.len() % frame == 0
    }
    pub fn remember(&self, completed: &mut HashSet<String>, key: Option<String>) -> bool {
        self.audible && !self.aborted && key.is_some_and(|k| completed.insert(k))
    }
}
fn marker(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}
pub fn streaming_tts_turn_key(
    key: Option<&str>,
    turn: Option<&Value>,
    event: Option<&Value>,
) -> Option<String> {
    let key = key.filter(|k| !k.is_empty())?;
    let id = turn.and_then(marker).or_else(|| {
        let event = event?;
        marker(&event["message_id"])
            .filter(|s| !s.is_empty())
            .or_else(|| marker(&event["platform_update_id"]))
    })?;
    Some(format!("{key}:{id}"))
}
pub fn streaming_tts_should_skip_whole_file(
    completed: &HashSet<String>,
    key: Option<&str>,
    turn: Option<&Value>,
    event: Option<&Value>,
) -> bool {
    streaming_tts_turn_key(key, turn, event).is_some_and(|id| completed.contains(&id))
}
