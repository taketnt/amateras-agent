use serde_json::Value;
use std::collections::HashMap;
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
/// Iterative longest common contiguous blocks with SequenceMatcher's popular-item rule.
fn ratio(a: &[char], b: &[char]) -> f64 {
    let mut index = HashMap::<char, Vec<usize>>::new();
    for (i, &c) in b.iter().enumerate() {
        index.entry(c).or_default().push(i);
    }
    if b.len() >= 200 {
        index.retain(|_, p| p.len() <= 1 + b.len() / 100);
    }
    let mut todo = vec![(0, a.len(), 0, b.len())];
    let mut total = 0;
    while let Some((lo, hi, left, right)) = todo.pop() {
        let (mut x, mut y, mut n) = (lo, left, 0);
        let mut prev = HashMap::<usize, usize>::new();
        for (i, &c) in a.iter().enumerate().take(hi).skip(lo) {
            let mut next = HashMap::new();
            for &j in index.get(&c).into_iter().flatten() {
                if j < left {
                    continue;
                }
                if j >= right {
                    break;
                }
                let len = prev.get(&j).copied().unwrap_or(0) + 1;
                next.insert(j + 1, len);
                if len > n {
                    n = len;
                    x = i + 1 - n;
                    y = j + 1 - n;
                }
            }
            prev = next;
        }
        while x > lo && y > left && a[x - 1] == b[y - 1] {
            x -= 1;
            y -= 1;
            n += 1;
        }
        while x + n < hi && y + n < right && a[x + n] == b[y + n] {
            n += 1;
        }
        if n == 0 {
            continue;
        }
        total += n;
        if lo < x && left < y {
            todo.push((lo, x, left, y));
        }
        if x + n < hi && y + n < right {
            todo.push((x + n, hi, y + n, right));
        }
    }
    2.0 * total as f64 / (a.len() + b.len()) as f64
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
