//! Interactive path completion only against the session's frozen host policy.
use serde_json::{json, Value};
use std::path::Path;
pub fn complete_path<'a>(
    session: &str,
    params: &Value,
    authorize: impl FnOnce(&str) -> Result<Option<&'a Path>, &'static str>,
    list: impl FnOnce(&Path, &str) -> Vec<Value>,
) -> Result<Value, &'static str> {
    let invalid = "invalid_params";
    let obj = params.as_object().ok_or(invalid)?;
    if obj.iter().any(|(k, v)| {
        !matches!(k.as_str(), "session_id" | "profile" | "word" | "cwd") || !v.is_string()
    }) || obj.get("session_id").is_some_and(|id| id != session)
    {
        return Err(invalid);
    }
    let word = params["word"].as_str().unwrap_or_default();
    if word.is_empty() || session.is_empty() {
        return Ok(json!({"items":[]}));
    }
    let items = authorize(session)?
        .filter(|p| p.is_absolute())
        .map(|root| list(root, word))
        .unwrap_or_default();
    Ok(json!({"items":items}))
}

crate::native::inputs::fields! {
    Params {
        word => "",
    }
}
