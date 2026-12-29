use super::settings::{config_number, DEFAULT_LOCAL_MODEL};
use serde_json::{json, Value};

pub fn normalize_local_stt_language(
    language: &str,
    supported: Option<&[String]>,
) -> Option<String> {
    let raw = language.trim();
    let lang = match raw {
        "繁體中文" | "繁体中文" | "简体中文" | "簡體中文" => "zh".to_owned(),
        _ => raw.split(['-', '_']).next()?.to_ascii_lowercase(),
    };
    if !(lang.len() == 2 && lang.bytes().all(|b| b.is_ascii_alphabetic())
        || matches!(lang.as_str(), "haw" | "yue"))
    {
        return None;
    }
    supported
        .is_none_or(|list| list.iter().any(|s| s.eq_ignore_ascii_case(&lang)))
        .then_some(lang)
}
pub fn normalize_local_model(model: &str) -> &str {
    match model.trim() {
        ""
        | "whisper-1"
        | "gpt-4o-mini-transcribe"
        | "gpt-4o-transcribe"
        | "gpt-transcribe"
        | "whisper-large-v3-turbo"
        | "whisper-large-v3"
        | "distil-whisper-large-v3-en" => DEFAULT_LOCAL_MODEL,
        model => model,
    }
}
pub fn idle_unload_seconds(cfg: &Value) -> u64 {
    config_number(cfg, "unload_after_idle_seconds", 0.).max(0.) as u64
}
pub fn cuda_unavailable(error: &str) -> bool {
    let msg = error.to_ascii_lowercase();
    [
        "cublas",
        "cudnn",
        "cudart",
        "cannot be loaded",
        "cannot open shared object",
        "no kernel image is available",
        "no cuda-capable device",
        "cuda driver version is insufficient",
    ]
    .iter()
    .any(|s| msg.contains(*s))
}
pub fn transcription_options(cfg: &Value) -> Value {
    let vad = cfg["vad"].as_bool().unwrap_or(true);
    let mut opts = json!({"vad_filter":vad,"no_speech_threshold":config_number(cfg,"no_speech_prob_threshold",0.6),"log_prob_threshold":config_number(cfg,"logprob_threshold",-1.)});
    if vad {
        opts["vad_parameters"] =
            json!({"min_silence_duration_ms":config_number(cfg,"vad_min_silence_ms",500.) as i64});
    }
    opts
}
pub fn join_confident_segments(segments: &[Value], cfg: &Value) -> String {
    let no_speech = config_number(cfg, "no_speech_prob_threshold", 0.6);
    let logprob = config_number(cfg, "logprob_threshold", -1.);
    segments
        .iter()
        .filter(|s| {
            !(config_number(s, "no_speech_prob", f64::NAN) > no_speech
                && config_number(s, "avg_logprob", f64::NAN) < logprob)
        })
        .filter_map(|s| s["text"].as_str().map(str::trim))
        .collect::<Vec<_>>()
        .join(" ")
        .trim()
        .to_owned()
}
#[test]
fn confidence_requires_both_signals() {
    assert_eq!(
        normalize_local_stt_language("JA_jp", None).as_deref(),
        Some("ja")
    );
    assert_eq!(
        join_confident_segments(
            &[
                json!({"text":"a","no_speech_prob":0.6,"avg_logprob":-2}),
                json!({"text":"b","no_speech_prob":0.7,"avg_logprob":-2})
            ],
            &Value::Null
        ),
        "a"
    );
}
