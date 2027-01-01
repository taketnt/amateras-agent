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

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct LintFinding {
        severity: String,
        rule: String,
        message: String,
    }
}

pub const ORDERED_MARKETING_WORDS: &[&str] = &[
    "powerful",
    "comprehensive",
    "seamless",
    "advanced",
    "cutting-edge",
    "state-of-the-art",
    "revolutionary",
    "robust",
];

pub const ORDERED_FORBIDDEN_FILES: &[&str] = &[
    "README.md",
    "CHANGELOG.md",
    "install.sh",
    ".env",
    ".env.example",
    ".gitignore",
];

pub const ORDERED_EXPECTED_SECTIONS: &[&str] = &["When to Use", "When to use"];

pub fn lookup_shell_util_to_tool(key: &str) -> Option<&'static str> {
    match key {
        "grep" | "rg" => Some("search_files"),
        "cat" | "head" | "tail" => Some("read_file"),
        "sed" | "awk" => Some("patch"),
        "find" | "ls" => Some("search_files (target='files')"),
        _ => None,
    }
}

pub const INCIDENT_REF_PER_KCHAR: f64 = 0.5;
pub const MAX_REFERENCE_FILES: usize = 60;
pub const BODY_SOFT_BUDGET_CHARS: usize = 24_000;

crate::native::inputs::fields! {
    @module option_inputs;
    Frontmatter {
        description => "",
        metadata,
        name => "",
        platforms,
    }
}

crate::native::inputs::checks! {
    Frontmatter {
        has_platforms ["platforms"] truthy,
    }
}

crate::native::inputs::normalized! {
    Frontmatter {
        description_strip ["description"] trim true false => "",
        name_strip ["name"] trim true false => "",
    }
}
