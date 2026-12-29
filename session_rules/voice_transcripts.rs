//! Keep spoken context separate from the display and handoff views.
use serde_json::{Map, Value};
use std::collections::HashSet;

pub const VOICE_TRANSCRIPT_METADATA_KEY: &str = "voice_live_transcript";
pub const VOICE_CONTEXT_LIMIT: usize = 6000;
const HEAD: &str =
    "[Spoken in the live voice call before this message (transcript, newest last):\n";

fn lines(s: &str) -> Vec<&str> {
    // Match splitlines, including CRLF as one break and Unicode line boundaries.
    let mut out = Vec::new();
    let mut start = 0;
    for (i, c) in s.char_indices() {
        if matches!(
            c,
            '\n' | '\r' | '\u{b}' | '\u{c}' | '\u{1c}'
                ..='\u{1e}' | '\u{85}' | '\u{2028}' | '\u{2029}'
        ) {
            if !(c == '\n' && i > 0 && s.as_bytes()[i - 1] == b'\r') {
                out.push(&s[start..i]);
            }
            start = i + c.len_utf8();
        }
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}
pub fn merge_voice_windows(windows: &[&str]) -> String {
    let mut transcript = Vec::new();
    let mut previous = 0;
    for window in windows {
        let next = lines(window.trim());
        let overlap = (2..=previous.min(next.len()))
            .rev()
            .find(|&n| transcript[transcript.len() - n..] == next[..n])
            .unwrap_or_default();
        previous = next.len();
        transcript.extend_from_slice(&next[overlap..]);
    }
    let text = transcript.join("\n");
    let start = text
        .char_indices()
        .rev()
        .nth(VOICE_CONTEXT_LIMIT - 1)
        .map_or(0, |(i, _)| i);
    text[start..].trim().to_owned()
}

pub fn without_voice_transcript(message: &Value) -> Value {
    let mut clean = message.clone();
    if let Some(meta) = clean
        .get_mut("display_metadata")
        .and_then(Value::as_object_mut)
    {
        meta.remove(VOICE_TRANSCRIPT_METADATA_KEY);
    }
    clean
}

pub fn merged_batch_display_metadata(envelopes: &[Value]) -> Option<Value> {
    let mut shared: Option<Map<String, Value>> = None;
    let mut conflict = false;
    let mut spoken = Vec::new();
    for meta in envelopes.iter().filter_map(Value::as_object) {
        if let Some(s) = meta
            .get(VOICE_TRANSCRIPT_METADATA_KEY)
            .and_then(Value::as_str)
        {
            spoken.push(s)
        }
        let mut rest = meta.clone();
        rest.remove(VOICE_TRANSCRIPT_METADATA_KEY);
        if !rest.is_empty() {
            if let Some(first) = &shared {
                conflict |= rest != *first;
            } else {
                shared = Some(rest)
            }
        }
    }
    let mut result = shared.filter(|_| !conflict).unwrap_or_default();
    if !spoken.is_empty() {
        result.insert(
            VOICE_TRANSCRIPT_METADATA_KEY.into(),
            merge_voice_windows(&spoken).into(),
        );
    }
    (!result.is_empty()).then_some(Value::Object(result))
}

pub fn user_row_content(
    msg: &Value,
    text: Option<&Value>,
    quoted_lines: Option<&HashSet<String>>,
    budget: Option<usize>,
) -> Value {
    let content = text.unwrap_or(&msg["content"]);
    let Some(text) = content.as_str().filter(|_| msg["role"] == "user") else {
        return content.clone();
    };
    let Some(spoken) = msg["display_metadata"][VOICE_TRANSCRIPT_METADATA_KEY].as_str() else {
        return content.clone();
    };
    let mut room = budget
        .unwrap_or(usize::MAX)
        .saturating_sub(text.chars().count() + HEAD.len() + 2);
    let mut kept = Vec::new();
    for line in lines(spoken).into_iter().rev() {
        if quoted_lines.is_some_and(|set| !line.starts_with("User:") || set.contains(line)) {
            continue;
        }
        let cost = line.chars().count() + 1;
        if cost <= room {
            room -= cost;
            kept.push(line);
        }
    }
    if kept.is_empty() {
        return content.clone();
    }
    kept.reverse();
    format!("{text}\n{HEAD}{}\n]", kept.join("\n")).into()
}
