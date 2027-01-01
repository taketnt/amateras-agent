//! Offline catalog built from trusted, signature-checked local parse results.
use super::plugin_catalog_store::Cache;
use serde_json::{json, Value};
use std::{collections::BTreeSet, path::Path};

pub const CATALOG_TIERS: &[&str] = &["official", "verified", "community"];
pub const CATALOG_CATEGORIES: &[&str] = &[
    "desktop",
    "memory",
    "platform",
    "web",
    "tools",
    "voice",
    "automation",
    "models",
    "general",
];

pub fn valid_name(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"_-".contains(&c))
}

pub fn adopted(name: &str) -> bool {
    crate::providers::ADOPTED_PROVIDERS.contains(&name)
        || matches!(
            name,
            "slack"
                | "line"
                | "a2a"
                | "teams"
                | "google_chat"
                | "exa"
                | "disk-cleanup"
                | "kanban"
                | "security-guidance"
        )
}

pub fn exact_sha(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|c| c.is_ascii_hexdigit())
}

fn https_host(url: &str) -> Option<&str> {
    if url.contains(['\\', '@', '?', '#'])
        || url.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return None;
    }
    let host = url.strip_prefix("https://")?.split('/').next()?;
    host.split('.')
        .all(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-'))
        .then_some(host)
}

pub fn is_https_url(url: &str) -> bool {
    https_host(url).is_some()
}

pub fn is_allowed_image_url(url: &str) -> bool {
    https_host(url).is_some_and(|h| {
        h.eq_ignore_ascii_case("github.com")
            || h.to_ascii_lowercase().ends_with(".githubusercontent.com")
    })
}

pub fn normalize_repo(raw: &str) -> String {
    let text = raw
        .trim()
        .trim_end_matches('/')
        .trim_end_matches(".git")
        .to_ascii_lowercase();
    let parts = text
        .split_once("://")
        .map(|(_, tail)| tail)
        .unwrap_or(&text);
    let parts = parts.rsplit('@').next().unwrap_or(parts);
    parts.trim_start_matches("www.").replacen(':', "/", 1)
}

pub fn match_removed<'a>(candidate: &str, removed: &'a [Value]) -> Option<&'a Value> {
    let key = normalize_repo(candidate);
    removed.iter().find(|entry| {
        !key.is_empty()
            && (entry["name"] == candidate.trim()
                || entry["repo"]
                    .as_str()
                    .is_some_and(|r| normalize_repo(r) == key))
    })
}

pub fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| {
            s.as_str()
                .map(str::to_owned)
                .or_else(|| s.is_number().then(|| s.to_string()))
        })
        .collect()
}

pub fn entry_from_mapping(raw: &Value) -> Option<Value> {
    let field = |k: &str| raw[k].as_str().unwrap_or("").trim();
    let name = raw["name"].as_str()?;
    let repo = field("repo");
    let sha = field("sha").to_ascii_lowercase();
    let tier = raw["tier"].as_str().unwrap_or("community");
    let category = raw["category"].as_str().unwrap_or("desktop");
    let subdir = field("subdir");
    if !valid_name(name)
        || !adopted(name)
        || !is_https_url(repo)
        || !exact_sha(&sha)
        || !CATALOG_TIERS.contains(&tier)
        || !CATALOG_CATEGORIES.contains(&category)
        || (!subdir.is_empty()
            && subdir.split('/').any(|p| {
                matches!(p, "" | "." | "..")
                    || !p
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_@.+".contains(&b))
            }))
    {
        return None;
    }
    let version = field("version");
    let valid_version = (1..=32).contains(&version.len())
        && version.as_bytes()[0].is_ascii_alphanumeric()
        && version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b));
    let mut caps = json!({});
    for key in [
        "provides_tools",
        "provides_hooks",
        "provides_middleware",
        "requires_env",
    ] {
        caps[key] = json!(strings(&raw["capabilities"][key]));
    }
    let screenshots: Vec<_> = strings(&raw["screenshots"])
        .into_iter()
        .filter(|url| is_allowed_image_url(url))
        .collect();
    Some(json!({
        "name":name,"repo":repo,"sha":sha,"tier":tier,"category":category,"subdir":subdir,
        "title":field("title"),"description":field("description"),"maintainer":field("maintainer"),
        "version":if valid_version { version } else { "" },"requires_hermes":field("requires_hermes"),
        "image":if is_allowed_image_url(field("image")) { field("image") } else { "" },
        "docs_url":if is_https_url(field("docs_url")) { field("docs_url") } else { "" },
        "screenshots":screenshots,"readme":raw["readme"] != false,"onboarding":raw["onboarding"] == true,
        "default":raw["default"] == true && tier != "community","platforms":strings(&raw["platforms"]),
        "known_issues":strings(&raw["known_issues"]),"capabilities":caps
    }))
}

/// Signatures must come from the current trusted local source, not the cache itself.
pub fn load_catalog(
    root: &Path,
    cache: &Cache,
    signature: impl Fn(&Path) -> Option<Vec<Value>>,
    removed: &[Value],
) -> Vec<Value> {
    let mut entries = Vec::new();
    let mut seen = BTreeSet::new();
    for (path, (sig, data)) in cache {
        if path.parent() != Some(root)
            || path.extension().and_then(|s| s.to_str()) != Some("yaml")
            || path.ends_with("removed.yaml")
            || signature(path).as_ref() != Some(sig)
        {
            continue;
        }
        let Some(entry) = entry_from_mapping(data) else {
            continue;
        };
        let name = entry["name"].as_str().unwrap_or_default();
        let repo = entry["repo"].as_str().unwrap_or_default();
        if match_removed(name, removed).is_none()
            && match_removed(repo, removed).is_none()
            && seen.insert(name.to_string())
        {
            entries.push(entry);
        }
    }
    entries
}

pub fn filter_entries(entries: &[Value], query: &str) -> Vec<Value> {
    let q = query.trim().to_lowercase();
    entries
        .iter()
        .filter_map(entry_from_mapping)
        .filter(|e| {
            [&e["name"], &e["description"]]
                .into_iter()
                .chain(
                    e["capabilities"]["provides_tools"]
                        .as_array()
                        .into_iter()
                        .flatten(),
                )
                .any(|v| v.as_str().is_some_and(|s| s.to_lowercase().contains(&q)))
        })
        .collect()
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct RemovedEntry {
        name: String,
        repo: String => "",
        reason: String => "",
        date: String => "",
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct CatalogCapabilities {
        provides_tools: Vec<String> => [],
        provides_hooks: Vec<String> => [],
        provides_middleware: Vec<String> => [],
        requires_env: Vec<String> => [],
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct ReviewedScanFinding {
        pattern_id: String,
        file: String,
        lines: Vec<i64>,
        reason: String,
    }
}

pub fn matches_image_hosts(value: &str) -> bool {
    matches!(value, "raw.githubusercontent.com" | "github.com")
}

crate::native::patterns::compiled!(SHA_PATTERN, r#"^[0-9a-f]{40}$"#);

crate::native::patterns::compiled!(VERSION_PATTERN, r#"^[A-Za-z0-9][A-Za-z0-9._+-]{0,31}$"#);

crate::native::patterns::compiled!(NAME_PATTERN, r#"^[a-z0-9_-]{1,64}$"#);

crate::native::patterns::compiled!(
    DEFAULT_SPEC_CLAUSE_PATTERN,
    r#"\A(?:^\s*(>=|<=|==|!=|>|<)\s*\d+(\.\d+)*\s*$)"#
);

crate::native::patterns::compiled!(
    REVIEWED_FILE_PATTERN,
    r#"^[A-Za-z0-9._@+-]+(?:/[A-Za-z0-9._@+-]+)*$"#
);

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        capabilities,
        category || "desktop",
        default_field ["default"],
        description || "",
        docs_url || "",
        entries,
        generated_at,
        image || "",
        known_issues,
        maintainer || "",
        name || "",
        onboarding,
        platforms,
        readme,
        removed,
        repo || "",
        reviewed_scan_findings,
        screenshots,
        subdir || "",
        tier || "community",
        title || "",
        version || "",
    }
}

pub const LIVE_CATALOG_TTL_SECONDS: usize = 6 * 60 * 60;
pub const LIVE_CATALOG_MAX_STALE_SECONDS: usize = 24 * 60 * 60;
pub const LIVE_CATALOG_FAILURE_TTL_SECONDS: f64 = 60.0;
pub const REQUEST_TIMEOUT: f64 = 5.0;
pub const DOWNLOAD_DEADLINE_SECONDS: f64 = 60.0;
pub const MAX_LIVE_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_LIVE_REDIRECTS: usize = 5;
pub const YAML_CACHE_MAX: usize = 8192;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Caps {
        provides_hooks,
        provides_middleware,
        provides_tools,
        requires_env,
    }
    Raw {
        name,
    }
}

crate::native::inputs::required! {
    Raw {
        file,
        lines,
        pattern_id,
        reason,
    }
}

crate::native::inputs::checks! {
    Data {
        onboarding_is_true ["onboarding"] eq => true,
        readme_is_not_false ["readme"] ne => false,
    }
}

crate::native::inputs::normalized! {
    Data {
        description_strip ["description"] trim true true => "",
        docs_url_strip ["docs_url"] trim true true => "",
        image_strip ["image"] trim true true => "",
        maintainer_strip ["maintainer"] trim true true => "",
        sha_strip_lower ["sha"] trim_lower true true => "",
        subdir_strip ["subdir"] trim true true => "",
        title_strip ["title"] trim true true => "",
        version_strip ["version"] trim true true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remove_and_filter() {
        let mut row = json!({"name":"exa","repo":"https://github.com/org/repo","sha":"a".repeat(40),
            "default":true,"capabilities":{"provides_tools":["WebFetch"]}});
        assert_eq!(filter_entries(&[row.clone()], "fetch")[0]["default"], false);
        assert!(match_removed("git@github.com:org/repo.git", &[row.clone()]).is_some());
        row["name"] = json!("unselected");
        assert!(entry_from_mapping(&row).is_none());
    }

    #[test]
    fn drops_unsafe_links() {
        assert!(!is_allowed_image_url(
            "https://github.com.example.org/image"
        ));
        assert!(is_allowed_image_url(
            "https://raw.githubusercontent.com/org/path"
        ));
        assert!(!is_https_url("https://acct@example.org"));
    }
}
