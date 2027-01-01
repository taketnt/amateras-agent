use crate::utils::sequence_match::ratio;
use serde_json::Value;
pub const DEFAULT_TTS_ECHO_SIMILARITY_THRESHOLD: f64 = 0.6;
pub const MIN_FRAGMENT_LENGTH_FOR_ECHO: usize = 10;
pub const WHISPER_HALLUCINATIONS: &[&str] = &[
    "thank you",
    "thanks for watching",
    "subscribe to my channel",
    "like and subscribe",
    "please subscribe",
    "thank you for watching",
    "bye",
    "you",
    "the end",
    "продолжение следует",
    "sous-titres",
    "sous-titres réalisés par la communauté d'amara.org",
    "sottotitoli creati dalla comunità amara.org",
    "untertitel von stephanie geiges",
    "amara.org",
    "www.mooji.org",
    "ご視聴ありがとうございました",
];
pub fn is_whisper_hallucination(transcript: &str) -> bool {
    let s = transcript.trim().to_lowercase();
    if WHISPER_HALLUCINATIONS.contains(&s.trim_end_matches(['.', '!'])) {
        return true;
    }
    let mut rest = s.as_str();
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || ".,!".contains(c));
        if rest.is_empty() {
            return true;
        }
        let Some(tail) = ["thank you", "thanks", "bye", "you", "okay", "ok", "the end"]
            .iter()
            .find_map(|p| rest.strip_prefix(*p))
        else {
            return false;
        };
        rest = tail;
    }
}
pub fn load_voice_stop_phrases(cfg: &Value) -> Vec<String> {
    let raw = &cfg["voice"]["stop_phrases"];
    let entries = match raw {
        Value::Array(v) => v.as_slice(),
        Value::String(_) => std::slice::from_ref(raw),
        _ => return vec!["stop".into()],
    };
    entries
        .iter()
        .filter_map(|v| match v {
            Value::String(s) => Some(s.trim().to_lowercase()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        })
        .filter(|v| !v.is_empty())
        .collect()
}
pub fn is_voice_stop_phrase(text: &str, phrases: &[String]) -> bool {
    let s = text.trim().to_lowercase();
    let normalized = s.trim_matches(|c| ".,!?;: \t\n\"'".contains(c));
    !normalized.is_empty() && phrases.iter().any(|v| v == normalized)
}
pub fn voice_stop_hint(phrases: &[String]) -> String {
    phrases
        .first()
        .map(|v| format!("Say \"{v}\" to end the voice chat."))
        .unwrap_or_default()
}
fn normalized(text: &str) -> Vec<char> {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
        .chars()
        .collect()
}
pub fn is_tts_echo(text: &str, spoken: &str, threshold: f64) -> bool {
    let (a, b) = (normalized(text), normalized(spoken));
    if a.is_empty() || b.is_empty() {
        return false;
    }
    ratio(&a, &b) >= threshold
        || a.len() >= MIN_FRAGMENT_LENGTH_FOR_ECHO
            && a.len() < b.len()
            && b.windows(a.len()).any(|part| ratio(&a, part) >= threshold)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn transcript_filters() {
        assert!(is_whisper_hallucination("Okay! THANK YOU, bye."));
        assert!(is_whisper_hallucination("ご視聴ありがとうございました"));
        assert!(!is_whisper_hallucination("thank you for the help"));
        assert!(is_voice_stop_phrase(" 'STOP!' ", &["stop".into()]));
        assert!(is_tts_echo(
            "a long fragment",
            "prefix A LONG   FRAGMENT suffix",
            1.0
        ));
        assert!(!is_tts_echo("cat", "a very long cat sentence", 1.0));
    }
}
