use serde_json::Value;
pub struct Revocation {
    repo: String,
    hash: String,
    pub action: String,
    pub reason: String,
}
impl Revocation {
    pub fn parse(row: &Value) -> Option<Self> {
        let norm = |k: &str| {
            row[k]
                .as_str()
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase()
        };
        let repo = norm("repo");
        let hash = norm("hash");
        if repo.is_empty() && hash.is_empty() {
            return None;
        }
        if !repo.is_empty() {
            let (owner, name) = repo.split_once('/')?;
            if !owner
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphanumeric)
                || !owner
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-')
                || name.is_empty()
                || !name
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_-.".contains(&c))
            {
                return None;
            }
        }
        if !hash.is_empty()
            && !hash
                .strip_prefix("sha256:")
                .is_some_and(|v| v.len() == 16 && v.bytes().all(|c| c.is_ascii_hexdigit()))
        {
            return None;
        }
        Some(Self {
            repo,
            hash,
            action: norm("action"),
            reason: row["reason"].as_str().unwrap_or("").into(),
        })
    }
    pub fn matches(&self, repo: &str, digest: &str) -> bool {
        !self.repo.is_empty() && self.repo.eq_ignore_ascii_case(repo.trim())
            || !self.hash.is_empty() && self.hash.eq_ignore_ascii_case(digest.trim())
    }
}

crate::native::failure::named! {
    SkillRevoked: ["Exception"],
}

pub const ORDERED_REPO_METADATA: &[&str] = &["source_url", "repo_url", "upstream_repo"];

pub fn lookup_repo_hosts(key: &str) -> Option<&'static str> {
    match key {
        "github.com" | "raw.githubusercontent.com" | "codeload.github.com" | "skills.sh" => {
            Some("")
        }
        "api.github.com" => Some("repos"),
        "cdn.jsdelivr.net" => Some("gh"),
        _ => None,
    }
}

pub const ORDERED_SKILLS_SH_PREFIXES: &[&str] =
    &["skills-sh/", "skills.sh/", "skils-sh/", "skils.sh/"];

crate::native::patterns::compiled!(REPO_PATTERN, r#"\A(?:[a-z0-9][a-z0-9-]*/[a-z0-9._-]+)\z"#);

crate::native::patterns::compiled!(HASH_PATTERN, r#"\A(?:sha256:[0-9a-f]{16})\z"#);

crate::native::inputs::fields! {
    @module result_inputs;
    Record {
        content_hash || "",
        identifier || "",
        install_path,
        metadata,
        source || "",
    }
    Row {
        action,
        date || "",
        reason || "",
    }
}

pub const REFRESH_SECONDS: usize = 60 * 60;
pub const INSTALL_REFRESH_SECONDS: usize = 5 * 60;
pub const DOWNLOAD_SECONDS: f64 = 10.0;
pub const FAILURE_SECONDS: f64 = 60.0;

crate::native::inputs::required! {
    Entry {
        name,
        path,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Document {
        revoked,
    }
}
