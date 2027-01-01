//! Local review of pinned plugin packs. Parsing never grants permissions or installs a plugin.
use super::plugin_catalog::{adopted, exact_sha, normalize_repo};
use super::plugins_cmd_catalog::resolve_catalog_name;
use serde_json::{json, Value};
use std::collections::BTreeSet;

pub const MAX_PACK_BYTES: usize = 1024 * 1024;

fn forbidden(key: &str) -> bool {
    let key = key.trim().to_ascii_lowercase();
    let flat = key.replace(['-', '_'], "");
    key.is_empty()
        || key.starts_with("allow_")
        || matches!(flat.as_str(), "grantedcapabilities" | "capabilitiesconsent")
        || [
            "token",
            "secret",
            "password",
            "passwd",
            "apikey",
            "privatekey",
            "credential",
            "auth",
        ]
        .iter()
        .any(|s| flat.contains(*s))
}

fn safe(value: &Value, depth: usize) -> bool {
    if depth > 64 {
        return false;
    }
    match value {
        Value::Object(obj) => obj.iter().all(|(k, v)| !forbidden(k) && safe(v, depth + 1)),
        Value::Array(rows) => rows.iter().all(|v| safe(v, depth + 1)),
        _ => true,
    }
}

pub fn validate_config_seed(name: &str, seed: &Value) -> Result<(), &'static str> {
    if !adopted(name) || !seed.is_object() || !safe(seed, 0) {
        return Err("invalid, secret, or reserved plugin setting");
    }
    Ok(())
}

pub fn seed_plugin_config(
    config: &mut Value,
    name: &str,
    seed: &Value,
) -> Result<usize, &'static str> {
    validate_config_seed(name, seed)?;
    let mut target = config;
    for key in ["plugins", "entries", name] {
        let obj = target
            .as_object_mut()
            .ok_or("invalid configuration section")?;
        target = obj.entry(key).or_insert_with(|| json!({}));
    }
    let obj = target.as_object_mut().ok_or("invalid plugin settings")?;
    let before = obj.len();
    for (key, value) in seed.as_object().into_iter().flatten() {
        obj.entry(key.as_str()).or_insert_with(|| value.clone());
    }
    Ok(obj.len() - before)
}

fn source_id(raw: &str) -> String {
    let repo = raw.strip_prefix("github:").unwrap_or(raw);
    if repo.contains("://") || repo.starts_with("git@") {
        normalize_repo(repo)
    } else {
        normalize_repo(&format!("https://github.com/{repo}"))
    }
}

/// A trusted host decodes local YAML. Every reference must resolve to the shipped catalog pin.
pub fn parse_pack(
    text: &str,
    decode: impl FnOnce(&str) -> Option<Value>,
    catalog: &[Value],
    removed: &[Value],
    platform: &str,
) -> Result<Value, &'static str> {
    if text.len() > MAX_PACK_BYTES {
        return Err("pack too large");
    }
    let raw = decode(text).ok_or("invalid pack document")?;
    let meta = if raw["pack"].is_object() {
        &raw["pack"]
    } else {
        &raw
    };
    let name = meta["name"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or("missing pack name")?;
    let rows = raw["plugins"]
        .as_array()
        .filter(|a| !a.is_empty())
        .ok_or("missing plugin list")?;
    let mut plugins = Vec::new();
    let mut seen = BTreeSet::new();
    for row in rows {
        let pin = row["ref"]
            .as_str()
            .or_else(|| row["version"].as_str())
            .map(str::trim)
            .filter(|s| exact_sha(s))
            .ok_or("pack requires a full commit SHA")?
            .to_ascii_lowercase();
        let sub = row["subdir"].as_str().unwrap_or("").trim_matches('/');
        let repo = row
            .get("repo")
            .or_else(|| row.get("source"))
            .map(|v| v.as_str().ok_or("invalid repository"))
            .transpose()?;
        let id = if let Some(n) = row["name"].as_str() {
            n.trim()
        } else {
            let source = source_id(repo.ok_or("missing plugin identifier")?);
            let mut matches = catalog.iter().filter(|e| {
                e["repo"]
                    .as_str()
                    .is_some_and(|r| normalize_repo(r) == source)
                    && e["subdir"].as_str().unwrap_or("") == sub
            });
            let n = matches
                .next()
                .and_then(|e| e["name"].as_str())
                .ok_or("unapproved repository")?;
            if matches.next().is_some() {
                return Err("ambiguous repository");
            }
            n
        };
        let entry = resolve_catalog_name(catalog, removed, id, platform)?;
        if entry["sha"] != pin.as_str()
            || !seen.insert(id.to_string())
            || repo.is_some_and(|r| {
                source_id(r) != normalize_repo(entry["repo"].as_str().unwrap_or(""))
            })
            || (row.get("subdir").is_some() && (sub.is_empty() || entry["subdir"] != sub))
        {
            return Err("duplicate or mismatched catalog pin");
        }
        plugins.push(json!({"name":id,"ref":pin,"repo":entry["repo"],"subdir":entry["subdir"]}));
    }
    let mut config = json!({});
    if !raw["config"].is_null() {
        for (id, seed) in raw["config"]
            .as_object()
            .ok_or("invalid pack configuration")?
        {
            if !seen.contains(id) {
                return Err("configuration for unlisted plugin");
            }
            validate_config_seed(id, seed)?;
            config[id.as_str()] = seed.clone();
        }
    }
    if !raw["skills"].is_null() && !raw["skills"].is_array() {
        return Err("invalid skill list");
    }
    Ok(
        json!({"name":name,"description":meta["description"].as_str().unwrap_or(""),
        "author":meta["author"].as_str().unwrap_or(""),"version":meta["version"].as_str().unwrap_or(""),
        "plugins":plugins,"config":config,"skills":super::plugin_catalog::strings(&raw["skills"])}),
    )
}

crate::hermes_cli::config::readers! {
    Config {
        plugins_entries ["plugins", "entries"],
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct PackInstallResult {
        display: String,
        ok: bool,
        installed_name: Option<String> => null,
        error: Option<String> => null,
    }
}

crate::native::failure::named! {
    PackError: ["Exception"],
}

pub fn matches_reserved_entry_keys(value: &str) -> bool {
    matches!(value, "granted_capabilities" | "capabilities_consent")
}

crate::native::patterns::compiled!(EXACT_SHA_PATTERN, r#"\A(?:^[0-9a-fA-F]{40}$)\z"#);

crate::native::patterns::compiled!(
    GITHUB_HTTPS_PATTERN,
    r#"^https://github\.com/(?P<owner>[^/\s]+)/(?P<repo>[^/\s#]+?)(?:\.git)?$"#
);

crate::native::inputs::fields! {
    @module result_inputs;
    Item {
        name,
        ref_field ["ref"],
        repo,
        source,
        subdir,
        version,
    }
    Record {
        revision,
        source,
    }
}

pub const FETCH_TIMEOUT: f64 = 15.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Config {
        plugins || {},
    }
    Meta {
        description || "",
        name,
        version || "",
    }
    Raw {
        config || {},
        pack,
        plugins,
        skills || [],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Item {
        name_or_repo ["name", "repo"],
        ref_or_version ["ref", "version"],
        repo_or_source ["repo", "source"],
    }
}

crate::native::inputs::edits! {
    Config {
        setdefault_plugins insert ["plugins"] => {},
    }
}

crate::native::inputs::assign! {
    Doc {
        set_config ["config"],
    }
    Entry {
        set_subdir ["subdir"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_nested_grants_and_secrets() {
        for key in [
            "granted_capabilities",
            "allow_network",
            "api-key",
            "Password",
        ] {
            assert!(validate_config_seed("exa", &json!({"settings":[{(key):true}]})).is_err());
        }
    }

    #[test]
    fn seeds_only_missing_keys() {
        let mut cfg = json!({"plugins":{"entries":{"exa":{"limit":5}}}});
        assert_eq!(
            seed_plugin_config(&mut cfg, "exa", &json!({"limit":9,"enabled":false})),
            Ok(1)
        );
        assert_eq!(cfg["plugins"]["entries"]["exa"]["limit"], 5);
    }

    #[test]
    fn pin_is_required() {
        let data = json!({"name":"pack","plugins":[{"name":"exa","ref":"main"}]});
        assert!(parse_pack("", |_| Some(data), &[], &[], "linux").is_err());
    }
}
