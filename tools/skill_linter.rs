use crate::agent::skill_utils::parse_frontmatter;
pub fn valid_name(s: &str) -> bool {
    s.len() <= 128
        && s.as_bytes()
            .first()
            .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'-' | b'_'))
}
pub fn lint_content(
    expected: &str,
    raw: &str,
    limit: usize,
) -> Result<Vec<&'static str>, &'static str> {
    let (meta, body) = parse_frontmatter(raw).ok_or("invalid frontmatter")?;
    let name = meta["name"].as_str().ok_or("missing name")?;
    if !valid_name(name) {
        return Err("name-format");
    }
    if name != expected {
        return Err("name-dir-mismatch");
    }
    if body.trim().is_empty() {
        return Err("empty body");
    }
    let desc = meta["description"].as_str().unwrap_or("").trim();
    if desc.is_empty() {
        return Err("missing description");
    }
    let mut warnings = Vec::new();
    if desc.chars().count() > limit {
        warnings.push("description-length")
    }
    if ["version", "author", "license"]
        .iter()
        .any(|key| meta.get(key).is_none())
    {
        warnings.push("missing-metadata")
    }
    Ok(warnings)
}

crate::native::records::record! {
    pub struct LintFinding {
        severity: String,
        rule: String,
        message: String,
    }
}
