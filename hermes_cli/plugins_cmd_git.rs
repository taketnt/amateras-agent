//! Git identity and metadata checks over already staged local material.
use serde_json::Value;
use std::path::Path;

pub fn normalize_exact_revision(revision: &str) -> Result<String, &'static str> {
    if revision.len() != 40 || !revision.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("expected a full 40-character commit SHA");
    }
    Ok(revision.to_ascii_lowercase())
}

pub fn pinned_revision<'a>(name: &str, metadata: &'a Value) -> Option<&'a str> {
    let row = &metadata[name];
    if row["pinned"] == true {
        row["revision"].as_str()
    } else {
        None
    }
}

pub fn pin_annotation(name: &str, metadata: &Value) -> Option<String> {
    let pin = normalize_exact_revision(pinned_revision(name, metadata)?).ok()?;
    Some(format!("git pinned@{}", &pin[..8]))
}

pub fn scrub_git_url(url: &str) -> Result<String, &'static str> {
    let (scheme, body) = url.split_once("://").ok_or("invalid source")?;
    if !matches!(scheme, "http" | "https")
        || url.contains('\\')
        || url.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err("invalid source");
    }
    let base = body.split(['?', '#']).next().unwrap_or("");
    let (authority, path) = base.split_once('/').ok_or("missing repository")?;
    let host = authority
        .rsplit('@')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if host.is_empty()
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-:[]".contains(&b))
        || path.split('/').any(|part| {
            matches!(part, "" | "." | "..")
                || !part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        })
    {
        return Err("unsafe repository path");
    }
    Ok(format!("{scheme}://{host}/{path}"))
}

pub fn canonical_source(repo: &str, subdir: Option<&str>) -> Result<String, &'static str> {
    if !repo.starts_with("https://") {
        return Err("requires HTTPS repository identity");
    }
    let root = scrub_git_url(repo)?;
    let Some(subdir) = subdir.filter(|s| !s.is_empty()) else {
        return Ok(root);
    };
    if subdir.split('/').any(|p| {
        matches!(p, "" | "." | "..")
            || !p
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-+".contains(&b))
    }) {
        return Err("invalid plugin subdirectory");
    }
    Ok(format!("{root}#{subdir}"))
}

pub fn owns_checkout(target: &Path, git_top: &Path) -> bool {
    target.is_absolute()
        && target.symlink_metadata().is_ok_and(|m| m.is_dir())
        && matches!((target.canonicalize(), git_top.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

/// Called with the latest local sidecar under the publisher's lock.
pub fn update_install_record(
    metadata: &mut Value,
    name: &str,
    expected: Option<&Value>,
    replacement: Option<Value>,
) -> Result<(), &'static str> {
    let map = metadata.as_object_mut().ok_or("invalid install metadata")?;
    if map.get(name) != expected {
        return Err("install metadata changed");
    }
    if let Some(row) = replacement {
        if !row.is_object() {
            return Err("invalid install record");
        }
        map.insert(name.into(), row);
    } else {
        map.remove(name);
    }
    Ok(())
}

crate::native::patterns::compiled!(EXACT_COMMIT_PATTERN, r#"\A(?:^[0-9a-fA-F]{40}$)\z"#);

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        pinned,
        revision,
    }
}

crate::native::inputs::required! {
    Entry {
        revision,
    }
}

crate::native::inputs::checks! {
    Entry {
        pinned_is_true ["pinned"] eq => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn source_omits_userinfo_and_query() {
        let clean = canonical_source(
            "https://name:pass@EXAMPLE.org/team/repo?private=x",
            Some("dir"),
        )
        .unwrap();
        assert_eq!(clean, "https://example.org/team/repo#dir");
        assert!(canonical_source("https://example.org/team/repo", Some("../other")).is_err());
        assert!(normalize_exact_revision("main").is_err());
    }

    #[test]
    fn metadata_compare_and_swap_keeps_unrelated_rows() {
        let mut doc = json!({"a":{},"b":{}});
        assert!(update_install_record(&mut doc, "a", None, None).is_err());
        update_install_record(&mut doc, "a", Some(&json!({})), None).unwrap();
        assert_eq!(doc, json!({"b":{}}));
    }
}
