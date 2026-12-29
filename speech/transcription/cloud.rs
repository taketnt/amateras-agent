//! Decode host-supplied responses without transporting credentials or audio.
use serde_json::{json, Value};

pub fn sdk_prompt_kwargs(language: Option<&str>, prompt: Option<&str>) -> Value {
    let mut obj = json!({});
    if let Some(s) = language.filter(|s| !s.is_empty()) {
        obj["language"] = json!(s)
    }
    if let Some(s) = prompt.filter(|s| !s.is_empty()) {
        obj["prompt"] = json!(s)
    }
    obj
}
pub fn unwrap_json_transcript_layers(mut text: String) -> String {
    for _ in 0..8 {
        if !text.trim().starts_with('{') {
            break;
        }
        let Ok(obj) = serde_json::from_str::<Value>(&text) else {
            break;
        };
        let Some(inner) = obj["text"].as_str() else {
            break;
        };
        text = inner.to_owned();
    }
    text
}
fn asr_body(text: &str) -> Option<&str> {
    let lower = text.to_ascii_lowercase();
    let rest = lower.strip_prefix("language")?;
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let rest = rest.trim_start();
    let rest2 =
        rest.trim_start_matches(|c: char| c.is_alphanumeric() || matches!(c, '_' | '.' | '-'));
    if rest.len() == rest2.len() {
        return None;
    }
    let mut rest = rest2.trim_start();
    if let Some(after) = rest.strip_prefix("<audio_language>") {
        rest = after[after.find('<')?..]
            .strip_prefix("</audio_language>")?
            .trim_start();
    }
    let body = rest.strip_prefix("<asr_text>")?;
    Some(text[text.len() - body.len()..].trim())
}
pub fn extract_transcript_text(response: &Value) -> Result<String, String> {
    let raw = if response.is_object() {
        response["text"]
            .as_str()
            .ok_or_else(|| {
                response["error"]
                    .as_str()
                    .unwrap_or("Transcription response contained no text")
                    .to_owned()
            })?
            .to_owned()
    } else {
        response
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| response.to_string())
    };
    let text = unwrap_json_transcript_layers(raw);
    let text = text.trim();
    Ok(asr_body(text).unwrap_or(text).into())
}
#[test]
fn nested_response() {
    assert_eq!(
        extract_transcript_text(
            &json!({"text":json!({"text":"Language ja <ASR_TEXT> 日本語 "}).to_string()})
        )
        .unwrap(),
        "日本語"
    );
    assert!(extract_transcript_text(&json!({"error":"unavailable"})).is_err());
}
