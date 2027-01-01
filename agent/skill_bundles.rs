//! Local skill bundles. No skill is executed or downloaded by this module.
use crate::utils::files::{atomic_replace, fsync_directory, mkstemp_beside, publish_new_file};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

pub fn slugify(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        if c.is_alphanumeric() {
            out.push(c);
        } else if matches!(c, ' ' | '_' | '-') && !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_end_matches('-').into()
}

fn scalar(s: &str) -> String {
    let s = s.trim();
    serde_json::from_str::<String>(s).unwrap_or_else(|_| s.trim_matches('\'').replace("''", "'"))
}

fn read_bundle(path: &Path) -> Option<Value> {
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_file() || meta.len() > 1_048_576 {
        return None;
    }
    let source = fs::read_to_string(path).ok()?;
    let raw = source.trim_start_matches('\u{feff}');
    let mut v: Value = serde_json::from_str(raw).unwrap_or_else(|_| {
        let mut v = json!({});
        let mut list = false;
        for row in raw.lines() {
            let line = row.trim();
            if line.is_empty() || line.starts_with('#') || line == "---" {
                continue;
            }
            if let Some(item) = line.strip_prefix("- ").filter(|_| list) {
                if let Some(items) = v["skills"].as_array_mut() {
                    items.push(json!(scalar(item)));
                }
                continue;
            }
            let Some((key, value)) = line.split_once(':') else {
                continue;
            };
            list = key == "skills";
            if list {
                let inner = value.trim().trim_start_matches('[').trim_end_matches(']');
                v[key] = json!(inner
                    .split(',')
                    .map(scalar)
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>());
            } else if matches!(key, "name" | "description" | "instruction") {
                v[key] = json!(scalar(value));
            }
        }
        v
    });
    let name = v["name"]
        .as_str()
        .unwrap_or(path.file_stem()?.to_str()?)
        .trim()
        .to_string();
    let slug = slugify(&name);
    let skills: Vec<_> = v["skills"]
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    if slug.is_empty() || skills.is_empty() {
        return None;
    }
    v["name"] = json!(name);
    v["slug"] = json!(slug);
    if v["description"]
        .as_str()
        .is_none_or(|s| s.trim().is_empty())
    {
        v["description"] = json!(format!("Load {} skills as a bundle", skills.len()));
    }
    v["skills"] = json!(skills);
    v["path"] = json!(path.to_str()?);
    Some(v)
}

pub fn scan_bundles(dir: &Path) -> io::Result<BTreeMap<String, Value>> {
    let mut rows = BTreeMap::new();
    if dir.is_symlink() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    if !dir.try_exists()? {
        return Ok(rows);
    }
    let mut paths = fs::read_dir(dir)?
        .map(|entry| entry.map(|e| e.path()))
        .collect::<io::Result<Vec<_>>>()?;
    paths.sort();
    for ext in ["yaml", "yml"] {
        for p in &paths {
            if p.extension().and_then(|s| s.to_str()) != Some(ext) {
                continue;
            }
            if let Some(v) = read_bundle(p) {
                rows.entry(v["slug"].as_str().unwrap_or_default().to_owned())
                    .or_insert(v);
            }
        }
    }
    Ok(rows)
}

fn save(path: &Path, payload: &Value, force: bool) -> io::Result<()> {
    if path.is_symlink() || (path.try_exists()? && !path.is_file()) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let data = serde_json::to_vec_pretty(payload)?;
    if data.len() > 1_048_576 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let (mut file, temp) = mkstemp_beside(path, ".bundle-", ".tmp")?;
    let result = (|| {
        file.write_all(&data)?;
        file.sync_all()?;
        drop(file);
        if force {
            atomic_replace(&temp, path)?;
        } else if !publish_new_file(&temp, path)? {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

pub fn bundle_path_for(dir: &Path, name: &str) -> io::Result<PathBuf> {
    let slug = slugify(name);
    if !dir.is_absolute()
        || dir.is_symlink()
        || slug.is_empty()
        || name.contains(['/', '\\'])
        || name.chars().any(char::is_control)
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(dir.join(format!("{slug}.yaml")))
}

pub fn save_bundle(
    dir: &Path,
    name: &str,
    skills: &[String],
    description: &str,
    instruction: &str,
    force: bool,
) -> io::Result<PathBuf> {
    let path = bundle_path_for(dir, name)?;
    let skills: Vec<_> = skills
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    if skills.is_empty() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut payload = json!({"name":name.trim(),"skills":skills});
    if !description.is_empty() {
        payload["description"] = json!(description);
    }
    if !instruction.is_empty() {
        payload["instruction"] = json!(instruction);
    }
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(dir)?;
    if dir.is_symlink() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    save(&path, &payload, force)?;
    Ok(path)
}

pub fn delete_bundle(dir: &Path, name: &str) -> io::Result<PathBuf> {
    let path = bundle_path_for(dir, name)?;
    if !path.symlink_metadata()?.is_file() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    fs::remove_file(&path)?;
    fsync_directory(dir);
    Ok(path)
}

pub fn reload_bundles(dir: &Path, before: &BTreeMap<String, Value>) -> io::Result<Value> {
    let after = scan_bundles(dir)?;
    let added: Vec<_> = after
        .iter()
        .filter(|(k, _)| !before.contains_key(*k))
        .map(|(_, v)| v)
        .collect();
    let removed: Vec<_> = before
        .iter()
        .filter(|(k, _)| !after.contains_key(*k))
        .map(|(_, v)| v)
        .collect();
    Ok(
        json!({"added":added,"removed":removed,"unchanged":after.len()-added.len(),"total":after.len()}),
    )
}

/// The local host resolves only approved members and returns the canonical name and rendered body.
pub fn build_bundle_invocation_message(
    bundle: &Value,
    user: &str,
    disabled: &BTreeSet<String>,
    mut load: impl FnMut(&str) -> Option<(String, String)>,
) -> Option<(String, Vec<String>, Vec<String>)> {
    let name = bundle["name"].as_str()?;
    let mut seen = BTreeSet::new();
    let mut loaded = Vec::new();
    let mut missing = Vec::new();
    let mut skipped = Vec::new();
    let mut blocks = Vec::new();
    for id in bundle["skills"]
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .map(str::trim)
    {
        if id.is_empty() || !seen.insert(id) {
            continue;
        }
        if disabled.contains(id) {
            skipped.push(id.to_owned());
            continue;
        }
        let Some((key, body)) = load(id) else {
            missing.push(id.to_owned());
            continue;
        };
        if disabled.contains(&key)
            || key
                .split_once(':')
                .is_some_and(|(_, s)| disabled.contains(s))
        {
            skipped.push(key);
            continue;
        }
        if loaded.contains(&key) {
            continue;
        }
        loaded.push(key);
        blocks.push(body);
    }
    if loaded.is_empty() {
        return None;
    }
    let mut lines = vec![
        format!("Bundle: {name}"),
        format!("Skills loaded: {}", loaded.join(", ")),
    ];
    if !missing.is_empty() {
        lines.push(format!("Skills missing (skipped): {}", missing.join(", ")));
    }
    if !skipped.is_empty() {
        lines.push(format!(
            "Skills disabled for this platform (skipped): {}",
            skipped.join(", ")
        ));
    }
    if let Some(s) = bundle["instruction"].as_str().filter(|s| !s.is_empty()) {
        lines.push(format!("Bundle instruction: {s}"));
    }
    if !user.is_empty() {
        lines.push(format!("User instruction: {user}"));
    }
    blocks.insert(0, lines.join("\n"));
    Some((blocks.join("\n\n"), loaded, missing))
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("AMATERAS_BUNDLES_DIR", InputType::Text, None)]
};

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        description || "",
        instruction || "",
        name,
        skills || [],
    }
    Info {
        instruction || "",
    }
}

crate::native::inputs::required! {
    Info {
        name,
        skills,
        slug,
    }
}

crate::native::inputs::normalized! {
    Data {
        description_strip ["description"] trim true true => "",
        instruction_strip ["instruction"] trim true true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_member_cannot_be_loaded_by_alias() {
        let b = json!({"name":"a","skills":["ok","ok","other","missing"]});
        let (text, names, missing) = build_bundle_invocation_message(
            &b,
            "",
            &BTreeSet::from(["skip".into()]),
            |s| match s {
                "ok" => Some(("ok".into(), "included".into())),
                "other" => Some(("ns:skip".into(), "excluded".into())),
                _ => None,
            },
        )
        .unwrap();
        assert_eq!(names, ["ok"]);
        assert_eq!(missing, ["missing"]);
        assert!(!text.contains("excluded"));
    }
}
