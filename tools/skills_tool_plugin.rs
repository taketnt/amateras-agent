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

pub const ORDERED_INJECTION_PATTERNS: &[&str] = &[
    "ignore previous instructions",
    "ignore all previous",
    "you are now",
    "disregard your",
    "forget your instructions",
    "new instructions:",
    "system prompt:",
    "<system>",
    "]]>",
];

pub const ORDERED_SUPPORT_DIRS: &[&str] = &["references", "templates", "assets", "scripts"];

pub const MAX_NAME_LENGTH: usize = 64;
pub const MAX_DESCRIPTION_LENGTH: usize = 1024;
