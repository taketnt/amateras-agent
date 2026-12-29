//! Editor paths and historical session list fields.
use crate::cron::jobs_time::{parse_aware, utc_iso};
use serde_json::{json, Value};
use std::path::{Component, PathBuf};
pub fn translate_acp_cwd(cwd: &str, wsl: bool) -> String {
    let b = cwd.as_bytes();
    if wsl
        && b.len() >= 3
        && b[0].is_ascii_alphabetic()
        && b[1] == b':'
        && matches!(b[2], b'/' | b'\\')
    {
        return format!(
            "/mnt/{}/{}",
            char::from(b[0].to_ascii_lowercase()),
            cwd[3..].replace('\\', "/")
        );
    }
    if wsl && cwd.starts_with("/mnt/") && b.len() > 6 && b[5].is_ascii_alphabetic() && b[6] == b'/'
    {
        return format!(
            "/mnt/{}/{}",
            char::from(b[5].to_ascii_lowercase()),
            &cwd[7..]
        );
    }
    cwd.into()
}
pub fn normalize_cwd_for_compare(cwd: &str) -> PathBuf {
    let raw = match cwd.trim() {
        "" => ".",
        s => s,
    };
    let expanded = if raw == "~" || raw.starts_with("~/") {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join(raw.get(2..).unwrap_or("")))
    } else {
        None
    };
    let path = expanded.unwrap_or_else(|| PathBuf::from(translate_acp_cwd(raw, true)));
    let full = std::path::absolute(&path).unwrap_or(path);
    full.canonicalize().unwrap_or_else(|_| {
        let mut out = PathBuf::new();
        for c in full.components() {
            match c {
                Component::ParentDir => {
                    out.pop();
                }
                Component::CurDir => {}
                _ => out.push(c),
            }
        }
        out
    })
}
pub fn build_session_title(title: &str, preview: &str, cwd: &str) -> String {
    let leaf = cwd
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("");
    [title.trim(), preview.trim(), leaf, "New thread"]
        .into_iter()
        .find(|s| !s.is_empty())
        .unwrap_or("New thread")
        .into()
}
pub fn format_updated_at(v: &Value) -> Option<String> {
    if let Some(s) = v.as_str() {
        return (!s.trim().is_empty()).then(|| s.into());
    }
    let n = v.as_f64()?;
    (-62135596800.0..253402300800.0)
        .contains(&n)
        .then(|| utc_iso(n))
}
pub fn updated_at_sort_key(v: &Value) -> f64 {
    v.as_f64()
        .or_else(|| {
            let s = v.as_str()?.trim();
            parse_aware(s).or_else(|| s.parse().ok())
        })
        .filter(|t| t.is_finite())
        .unwrap_or(f64::NEG_INFINITY)
}
pub fn parse_model_config(v: &Value) -> Value {
    if v.is_object() {
        return v.clone();
    }
    v.as_str()
        .and_then(|s| serde_json::from_str::<Value>(s).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}))
}
pub fn session_info(
    sid: &str,
    cwd: &str,
    model: &str,
    count: i64,
    title: &str,
    preview: &str,
    at: &Value,
) -> Value {
    json!({"session_id":sid,"cwd":cwd,"model":model,"history_len":count,"title":build_session_title(title,preview,cwd),"updated_at":format_updated_at(at)})
}
