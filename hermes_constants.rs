//! Process-level Amateras paths. The source filename tracks the upstream tree.
use std::{env, fs, path::PathBuf};

fn user_home() -> Result<PathBuf, String> {
    let key = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    env::var_os(key)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or_else(|| format!("set AMATERAS_HOME or {key}"))
}

pub fn get_amateras_home() -> Result<PathBuf, String> {
    let raw = env::var("AMATERAS_HOME").or_else(|e| match e {
        env::VarError::NotPresent => Ok(String::new()),
        _ => Err("invalid AMATERAS_HOME encoding"),
    })?;
    let value = raw.trim();
    if value.is_empty() {
        return Ok(user_home()?.join(".amateras"));
    }
    let path = PathBuf::from(value);
    if let Ok(rest) = path.strip_prefix("~") {
        return Ok(user_home()?.join(rest));
    }
    Ok(path)
}

pub fn state_db(create: bool) -> Result<PathBuf, String> {
    let home = get_amateras_home()?;
    if create {
        let mut dir = fs::DirBuilder::new();
        dir.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            dir.mode(0o700);
        }
        dir.create(&home).map_err(|e| e.to_string())?;
    }
    if !home.symlink_metadata().map_err(|e| e.to_string())?.is_dir() {
        return Err("expected a local Amateras directory".into());
    }
    Ok(home.join("state.db"))
}

/// SQLite's NOFOLLOW rejects a symlink anywhere in the path, including system
/// ones such as macOS `/var`. Resolve the directory only, so that a database
/// file which is itself a symlink is still refused.
pub(crate) fn resolve_parent(path: &std::path::Path) -> Result<PathBuf, String> {
    let name = path.file_name().ok_or("database path has no file name")?;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| std::path::Path::new("."));
    Ok(fs::canonicalize(parent)
        .map_err(|e| e.to_string())?
        .join(name))
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("AMATERAS_CONTAINER", InputType::Text, None),
        Input::new("AMATERAS_DATA_DIR_SUFFIX", InputType::Text, None),
        Input::new("AMATERAS_GID", InputType::Integer, None),
        Input::new("AMATERAS_HOME", InputType::Text, None),
        Input::new("AMATERAS_HOME_MODE", InputType::Text, None),
        Input::new("AMATERAS_MANAGED", InputType::Text, None),
        Input::new("AMATERAS_SKIP_CHMOD", InputType::Text, None),
        Input::new("AMATERAS_UID", InputType::Integer, None),
        Input::new("LOCALAPPDATA", InputType::Text, None),
        Input::new("PATH", InputType::Text, None),
        Input::new("SUDO_USER", InputType::Text, None),
    ]
};

use serde_json::{json, Value};

pub fn parse_reasoning_effort(raw: &Value) -> Option<Value> {
    if raw == false || raw["enabled"] == false {
        return Some(json!({"enabled":false}));
    }
    if raw.is_object() {
        let level = raw["effort"].as_str()?.trim();
        return (!level.is_empty()).then(|| json!({"enabled":true,"effort":level}));
    }
    let level = raw.as_str()?.trim().to_ascii_lowercase();
    match level.as_str() {
        "none" | "false" | "disabled" => Some(json!({"enabled":false})),
        "minimal" | "low" | "medium" | "high" | "xhigh" | "max" | "ultra" | "persistent" => {
            Some(json!({"enabled":true,"effort":level}))
        }
        _ => None,
    }
}

fn numeric_separators(s: &str, from: u8, to: char) -> String {
    let b = s.as_bytes();
    let mut skip = 0;
    s.char_indices()
        .map(|(i, c)| {
            if i >= skip
                && i > 0
                && b[i] == from
                && b[i - 1].is_ascii_digit()
                && b.get(i + 1).is_some_and(u8::is_ascii_digit)
            {
                skip = i + 3;
                to
            } else {
                c
            }
        })
        .collect()
}

/// Try the original spelling before aliases. Only derive forms up to
/// aggregator/provider/slug; never recursively expand generated names.
pub fn canonical_model_variants(model: &str) -> Vec<String> {
    let mut forms = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut add = |s: &str| {
        let dashed = s.replace('.', "-");
        let dotted = s.replace('-', ".");
        for v in [
            s.to_owned(),
            dashed.clone(),
            dotted.clone(),
            numeric_separators(s, b'-', '.'),
            numeric_separators(s, b'.', '-'),
            numeric_separators(&dashed, b'-', '.'),
            numeric_separators(&dotted, b'.', '-'),
        ] {
            if !v.is_empty() && seen.insert(v.clone()) {
                forms.push(v)
            }
        }
    };
    add(model);
    if let Some((_, tail)) = model.split_once('/') {
        add(tail.rsplit('/').next().unwrap_or_default());
        if tail.contains('/') {
            add(tail)
        }
    }
    for (depth, prefixes) in [
        (
            0,
            &[
                "anthropic",
                "openai",
                "google",
                "openrouter",
                "groq",
                "mistral",
                "xai",
                "cohere",
                "perplexity",
                "together",
                "fireworks",
                "deepseek",
            ][..],
        ),
        (
            1,
            &["openrouter", "opencode", "fireworks", "groq", "together"][..],
        ),
    ] {
        for i in 0..forms.len() {
            if forms[i].matches('/').count() != depth {
                continue;
            }
            for prefix in prefixes {
                let v = format!("{prefix}/{}", forms[i]);
                if seen.insert(v.clone()) {
                    forms.push(v)
                }
            }
        }
    }
    forms
}

pub fn resolve_per_model_provider_routing<'a>(model: &str, models: &'a Value) -> Option<&'a Value> {
    let entries = models
        .as_object()
        .filter(|m| !m.is_empty() && !model.is_empty())?;
    canonical_model_variants(model)
        .iter()
        .find_map(|id| entries.get(id).filter(|v| v.is_object()))
}

pub fn resolve_per_model_reasoning_effort(model: &str, overrides: &Value) -> Option<Value> {
    let entries = overrides
        .as_object()
        .filter(|m| !m.is_empty() && !model.is_empty())?;
    let variants = canonical_model_variants(model);
    if let Some(found) = variants
        .iter()
        .find_map(|id| entries.get(id).and_then(parse_reasoning_effort))
    {
        return Some(found);
    }
    // An alias may retain a custom prefix after the selected route dropped it.
    let set: std::collections::HashSet<_> = variants.iter().collect();
    for (key, raw) in entries {
        let Some((_, suffix)) = key.split_once('/') else {
            continue;
        };
        let Some(effort) = parse_reasoning_effort(raw) else {
            continue;
        };
        let bare = suffix.rsplit('/').next().unwrap_or_default();
        if [bare, suffix].into_iter().any(|s| {
            canonical_model_variants(s)
                .iter()
                .any(|form| set.contains(form))
        }) {
            return Some(effort);
        }
    }
    None
}

pub fn resolve_reasoning_config(config: &Value, model: &str) -> Option<Value> {
    let agent = &config["agent"];
    let m = &config["model"];
    let id = if model.is_empty() {
        m.as_str()
            .or_else(|| m["default"].as_str().filter(|s| !s.is_empty()))
            .or_else(|| m["model"].as_str())
            .unwrap_or_default()
            .trim()
    } else {
        model
    };
    resolve_per_model_reasoning_effort(id, &agent["reasoning_overrides"])
        .or_else(|| parse_reasoning_effort(&agent["reasoning_effort"]))
}
