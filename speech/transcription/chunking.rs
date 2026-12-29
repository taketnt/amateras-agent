//! Local size and time planning. Limit facts cannot enable a provider.
use super::settings::{error_result, ok_result, MAX_FILE_SIZE};
use serde_json::{json, Value};
const MB: u64 = 1024 * 1024;
pub type Limit = (u64, Option<f64>);
pub fn upload_limit(provider: &str, model: Option<&str>) -> Limit {
    let bytes = match provider {
        "openai" | "groq" => 25 * MB,
        "mistral" | "xai" => 500 * MB,
        "elevenlabs" => 5 * 1024 * MB - 1,
        "gemini" => 70 * MB,
        _ => MAX_FILE_SIZE,
    };
    let seconds = match (provider, model) {
        ("mistral", _) => Some(3600.),
        ("openai", Some("gpt-4o-transcribe" | "gpt-4o-mini-transcribe")) => Some(450.),
        ("openai", Some("whisper-1")) => Some(600.),
        _ => None,
    };
    (bytes, seconds)
}
pub fn exceeds_upload_limit(bytes: u64, limit: Limit, duration: Option<f64>) -> bool {
    bytes > limit.0
        || limit
            .1
            .zip(duration)
            .is_some_and(|(cap, actual)| actual > cap)
}
pub fn silence_midpoints(log: &str) -> Vec<f64> {
    fn extract(log: &str, key: &str) -> Vec<f64> {
        log.split(key)
            .skip(1)
            .filter_map(|s| {
                let number: String = s
                    .chars()
                    .take_while(|c| c.is_ascii_digit() || matches!(*c, '.' | '-'))
                    .collect();
                number.parse::<f64>().ok().filter(|n| n.is_finite())
            })
            .collect()
    }
    extract(log, "silence_start: ")
        .into_iter()
        .zip(extract(log, "silence_end: "))
        .map(|(a, b)| (a.max(0.) + b) / 2.)
        .collect()
}
pub fn cut_points(duration: f64, target: f64, silences: &[f64]) -> Result<Vec<f64>, &'static str> {
    if !duration.is_finite() || duration <= 0. || !target.is_finite() || target <= 0. {
        return Err("invalid segment duration");
    }
    let lookback = 60f64.min(target / 4.);
    let mut cuts = Vec::new();
    let mut position = 0.;
    while duration - position > target {
        let ideal = position + target;
        let next = silences
            .iter()
            .copied()
            .filter(|s| *s >= ideal - lookback && *s <= ideal && *s > position)
            .reduce(f64::max)
            .unwrap_or(ideal);
        if next <= position || cuts.len() >= 100_000 {
            return Err("invalid segment count");
        }
        cuts.push(next);
        position = next;
    }
    Ok(cuts)
}
pub fn plan(
    bytes: u64,
    limit: Limit,
    duration: Option<f64>,
    silences: &[f64],
) -> Result<Vec<f64>, &'static str> {
    if !exceeds_upload_limit(bytes, limit, duration) {
        return Ok(vec![]);
    }
    let seconds = duration.ok_or("unknown audio duration")?;
    let mut target = limit.0 as f64 * 0.9 * seconds / bytes as f64;
    if let Some(max) = limit.1 {
        target = target.min(max * 0.9);
    }
    cut_points(seconds, target, silences)
}
pub fn combine(parts: &[Value], hallucination: impl Fn(&str) -> bool) -> Value {
    let mut texts = Vec::new();
    let mut provider = "";
    for (i, r) in parts.iter().enumerate() {
        if let Some(name) = r["provider"].as_str().filter(|s| !s.is_empty()) {
            provider = name;
        }
        if r["no_speech"] == true {
            continue;
        }
        if r["success"] != true {
            let mut fail = error_result(&format!(
                "Segment {}/{} failed: {}",
                i + 1,
                parts.len(),
                r["error"].as_str().unwrap_or("unknown error")
            ));
            fail["provider"] = json!(provider);
            return fail;
        }
        if let Some(text) = r["transcript"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !hallucination(s))
        {
            texts.push(text);
        }
    }
    if texts.is_empty() {
        let mut fail = error_result("Transcription returned an empty transcript");
        fail["no_speech"] = json!(true);
        fail["provider"] = json!(provider);
        return fail;
    }
    let mut out = ok_result(&texts.join(" "), provider);
    out["segments"] = json!(parts.len());
    out
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn segment_boundaries() {
        assert_eq!(
            cut_points(49., 20., &[14., 16., 19., 35.]).unwrap(),
            vec![19., 35.]
        );
        assert_eq!(
            silence_midpoints("silence_start: -1\nsilence_end: 3.0"),
            vec![1.5]
        );
        assert!(!exceeds_upload_limit(
            25 * MB,
            upload_limit("openai", Some("whisper-1")),
            Some(600.)
        ));
        assert!(cut_points(30., 0., &[]).is_err());
    }
}
