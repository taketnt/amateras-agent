use serde_json::Value;
pub fn public_frontmatter(meta: &Value) -> Value {
    let mut out = serde_json::Map::new();
    for key in [
        "name",
        "description",
        "license",
        "compatibility",
        "version",
        "author",
    ] {
        if let Some(text) = meta[key].as_str() {
            out.insert(key.into(), crate::agent::redact::diagnostic(text).into());
        }
    }
    Value::Object(out)
}
pub fn linked_file<'a>(files: &'a super::skills_hub_models::Files, path: &str) -> Option<&'a str> {
    if !super::skills_tool::support_path(path) {
        return None;
    }
    let raw = std::str::from_utf8(files.get(path)?).ok()?;
    super::skills_tool::vetted(raw).ok()?;
    Some(raw)
}
