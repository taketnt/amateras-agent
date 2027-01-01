//! Compare already verified local revisions. No remote, feed or package registry access.
use super::plugins_cmd_git::normalize_exact_revision;
use super::plugins_cmd_install::{adopted, snapshot_generation, PluginHost};
use serde_json::{json, Value};

pub fn version_is_newer(latest: &str, current: &str) -> Option<bool> {
    fn components(s: &str) -> Option<Vec<u64>> {
        let mut parts: Vec<u64> = s
            .trim()
            .trim_start_matches('v')
            .split('.')
            .map(|p| {
                if p.is_empty() || !p.bytes().all(|c| c.is_ascii_digit()) {
                    None
                } else {
                    p.parse().ok()
                }
            })
            .collect::<Option<_>>()?;
        while parts.last() == Some(&0) {
            parts.pop();
        }
        Some(parts)
    }
    Some(components(latest)? > components(current)?)
}

pub fn parse_feed_yml(
    text: &str,
    decode: impl FnOnce(&str) -> Option<Value>,
) -> Result<Value, &'static str> {
    if text.len() > 1024 * 1024 {
        return Err("feed too large");
    }
    let raw = decode(text)
        .filter(Value::is_object)
        .ok_or("invalid feed")?;
    let version = raw["version"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or("missing feed version")?;
    let mut out = json!({"version":version});
    for key in ["min_hermes", "notes_url"] {
        if let Some(s) = raw[key].as_str().map(str::trim).filter(|s| !s.is_empty()) {
            if key != "notes_url" || (s.starts_with("https://") && !s.contains(['@', '?', '#'])) {
                out[key] = json!(s);
            }
        }
    }
    let git = &raw["artifacts"]["git"];
    if !git.is_null() {
        out["artifacts"] = json!({"git":git.as_str().ok_or("invalid git artifact")?});
    }
    Ok(out)
}

pub fn check_local_provenance(name: &str, row: &Value, staged: &Value) -> Value {
    let class = match row["class"].as_str() {
        Some(c @ ("git" | "catalog" | "self-cloned" | "drift" | "manual")) => c,
        _ => "manual",
    };
    let current = normalize_exact_revision(row["revision"].as_str().unwrap_or("")).ok();
    let latest = normalize_exact_revision(staged["revision"].as_str().unwrap_or("")).ok();
    let mut result = json!({"name":name,"class":class,"current":current,"latest":null,
        "update_available":null,"needs_fixing":null,"min_hermes":null,"reason":""});
    if !matches!(class, "git" | "catalog") {
        result["reason"] = json!(match class {
            "self-cloned" => "review checkout ownership before adoption",
            "drift" => "installation provenance has changed",
            _ => "no managed provenance",
        });
    } else if row["pinned"] == true {
        result["reason"] = json!("pinned revision");
        result["update_available"] = json!(false);
    } else if row["manifest"]["update_url"] != row["update_url"] {
        result["needs_fixing"] = json!("update source changed; review local provenance");
    } else if row["revoked"] != false || staged["revoked"] == true {
        result["needs_fixing"] = json!("source withdrawn or not verified");
    } else if staged["local"] != true
        || staged["verified"] != true
        || latest.is_none()
        || current.is_none()
    {
        result["reason"] = json!("verified local revision unavailable");
    } else {
        let source = super::plugins_cmd_git::canonical_source(
            staged["repo"].as_str().unwrap_or(""),
            staged["subdir"].as_str(),
        );
        if source
            .as_ref()
            .map_or(true, |s| row["source"] != s.as_str())
            || staged["class"] != class
            || staged["manifest"]["name"] != name
            || staged["revoked"] != false
            || (class == "catalog" && staged["catalog_pin"].as_str() != latest.as_deref())
        {
            result["needs_fixing"] = json!("source or catalog pin mismatch");
        } else {
            result["latest"] = json!(latest);
            result["update_available"] = json!(current != latest);
            if staged["compatible"] != true {
                result["reason"] = json!("requires a compatible runtime");
                result["held"] = json!(true);
            }
        }
    }
    result
}

pub fn run_checks(snapshot: &Value) -> Result<Vec<Value>, &'static str> {
    snapshot_generation(snapshot)?;
    let mut rows: Vec<_> = snapshot["installed"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(name, _)| adopted(name))
        .map(|(name, row)| check_local_provenance(name, row, &snapshot["staged"][name.as_str()]))
        .collect();
    rows.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    Ok(rows)
}

pub fn check_updates(host: &mut dyn PluginHost, _args: &Value) -> Result<Value, &'static str> {
    Ok(Value::Array(run_checks(&host.snapshot()?)?))
}

crate::native::patterns::compiled!(FULL_GIT_SHA_PATTERN, r#"\A(?:[0-9a-fA-F]{40})\z"#);

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        artifacts,
        info || {},
        version,
    }
    Row {
        allow_removed,
        catalog,
        pinned,
        update_url || null,
    }
}

pub const FETCH_TIMEOUT: f64 = 10.0;
pub const MAX_FEED_BYTES: usize = 1024 * 1024;

crate::native::inputs::fields! {
    @module option_inputs;
    Artifacts {
        git,
    }
    Catalog {
        repo,
    }
    Feed {
        artifacts || {},
        version,
    }
}

crate::native::inputs::assign! {
    Out {
        set_artifacts ["artifacts"],
    }
}

crate::native::inputs::checks! {
    Row {
        pinned_is_true ["pinned"] eq => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pinned_plugin_and_drift() {
        let mut row = json!({"class":"git","pinned":true,"update_url":"private"});
        assert_eq!(
            check_local_provenance("exa", &row, &Value::Null)["update_available"],
            false
        );
        row["pinned"] = json!(false);
        let result = check_local_provenance("exa", &row, &Value::Null);
        assert!(!result["needs_fixing"].is_null());
        assert!(!result.to_string().contains("private"));
    }

    #[test]
    fn unknown_version_does_not_force_upgrade() {
        assert_eq!(version_is_newer("1.0.0", "1"), Some(false));
        assert_eq!(version_is_newer("1.10", "1.9"), Some(true));
        assert_eq!(version_is_newer("dev", "1.0"), None);
    }
}
