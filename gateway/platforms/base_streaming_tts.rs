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
        self.audible && key.is_some_and(|k| completed.insert(k))
    }
}
fn marker(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(true) => Some("True".into()),
        Value::Bool(false) => Some("False".into()),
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
        let message = &event["message_id"];
        // Python's event fallback uses truthiness. An explicit turn generation,
        // on the other hand, only falls back when it is absent or null.
        if message.is_null() || message == false || message == "" || message.as_f64() == Some(0.0) {
            marker(&event["platform_update_id"])
        } else {
            marker(message).or_else(|| marker(&event["platform_update_id"]))
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn explicit_turn_precedes_event_even_at_zero() {
        let event = json!({"message_id":"msg","platform_update_id":42});
        for (mark, expected) in [
            (json!(0), "chat:0"),
            (json!(""), "chat:"),
            (json!(false), "chat:False"),
            (Value::Null, "chat:msg"),
        ] {
            assert_eq!(
                streaming_tts_turn_key(Some("chat"), Some(&mark), Some(&event)).as_deref(),
                Some(expected)
            );
        }
        assert_eq!(streaming_tts_turn_key(None, Some(&json!(0)), None), None);
        assert_eq!(streaming_tts_turn_key(Some(""), None, Some(&event)), None);
        assert_eq!(streaming_tts_turn_key(Some("chat"), None, None), None);
    }

    #[test]
    fn missing_or_false_event_id_falls_back_to_update_id() {
        for mark in [json!(0), json!(false), json!(""), Value::Null] {
            let event = json!({"message_id":mark,"platform_update_id":0});
            assert_eq!(
                streaming_tts_turn_key(Some("a"), None, Some(&event)).as_deref(),
                Some("a:0")
            );
        }
        let event = json!({"message_id":"0","platform_update_id":"update"});
        assert_eq!(
            streaming_tts_turn_key(Some("a"), None, Some(&event)).as_deref(),
            Some("a:0")
        );
        assert_eq!(
            streaming_tts_turn_key(Some("a"), None, Some(&json!({}))),
            None
        );
    }

    #[test]
    fn cancellation_drops_late_pcm_but_never_replays_audible_output() {
        let mut handle = StreamingTtsHandle::default();
        assert_eq!(
            handle.audio_format,
            AudioFormat {
                sample_rate: 24000,
                channels: 1,
                sample_width: 2
            }
        );
        assert!(handle.accepts(&[1, 2]));
        assert!(!handle.accepts(&[1]));
        let mut completed = HashSet::new();
        assert!(!handle.remember(&mut completed, Some("a:4".into())));
        handle.audible = true;
        handle.abort();
        assert!(!handle.accepts(&[1, 2]));
        assert!(handle.remember(&mut completed, Some("a:4".into())));
        assert!(streaming_tts_should_skip_whole_file(
            &completed,
            Some("a"),
            Some(&json!(4)),
            None
        ));
        assert!(!streaming_tts_should_skip_whole_file(
            &completed,
            Some("a"),
            Some(&json!(5)),
            None
        ));
        assert!(!streaming_tts_should_skip_whole_file(
            &completed,
            Some("b"),
            Some(&json!(4)),
            None
        ));
    }
}
