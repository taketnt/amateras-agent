use super::{agent_plugins::validate_manifest, plugin_sdk::manifest::ManifestHost};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Component, Path, PathBuf},
};

fn manifest(path: &Path) -> Option<PathBuf> {
    ["plugin.yaml", "plugin.yml", "plugin.json"]
        .iter()
        .map(|name| path.join(name))
        .find(|p| !p.is_symlink() && p.is_file())
}

fn category(path: &Path) -> Option<Vec<PathBuf>> {
    let mut dirs = Vec::new();
    for entry in fs::read_dir(path).ok()? {
        let child = entry.ok()?;
        let name = child.file_name().into_string().ok()?;
        if !child.file_type().ok()?.is_dir() || name.starts_with('.') || name.starts_with("__") {
            continue;
        }
        let dir = child.path();
        manifest(&dir)?;
        dirs.push(dir);
    }
    dirs.sort();
    (!dirs.is_empty()).then_some(dirs)
}

/// Search only roots selected by the operator, in caller-provided priority order.
pub fn resolve_plugin_path(target: &Path, roots: &[PathBuf]) -> Option<PathBuf> {
    if target
        .components()
        .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
    {
        return None;
    }
    for base in roots {
        let Ok(base) = base.canonicalize() else {
            continue;
        };
        let Ok(path) = base.join(target).canonicalize() else {
            continue;
        };
        if path.starts_with(&base)
            && path.is_dir()
            && (manifest(&path).is_some() || category(&path).is_some())
        {
            return Some(path);
        }
    }
    None
}

pub fn check_manifest_v2(manifest: &Value) -> Vec<String> {
    let mut notes = Vec::new();
    if manifest["manifest_version"].as_u64().is_some_and(|v| v > 2) {
        notes.push("unsupported manifest generation".into());
    }
    if manifest["api_version"].as_i64().is_some_and(|v| v < 1) {
        notes.push("API generation must be positive".into());
    }
    for dep in manifest["requires_plugins"]
        .as_array()
        .into_iter()
        .flatten()
    {
        if dep["id"].as_str().is_none_or(str::is_empty) {
            notes.push("missing plugin dependency id".into());
        } else if dep["version_range"].as_str().is_some_and(|s| !s.is_empty()) {
            notes.push("dependency version range is advisory".into());
        }
    }
    for req in manifest["python_dependencies"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        if !req.contains('<') && !req.contains("==") && !req.contains("~=") {
            notes.push("missing dependency upper bound".into());
        }
    }
    notes
}

fn inspect(path: &Path, host: &dyn ManifestHost) -> Result<Value, &'static str> {
    let file = manifest(path).ok_or("missing manifest")?;
    let bytes = host.read_regular(&file)?;
    let text = std::str::from_utf8(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes))
        .map_err(|_| "invalid UTF-8")?;
    let mut notes = vec![];
    let doc = if file.ends_with("plugin.json") {
        validate_manifest(
            serde_json::from_str(text).map_err(|_| "invalid JSON")?,
            &mut notes,
        )?
    } else {
        host.load_yaml(text)?
    };
    let name = doc["name"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or("missing plugin name")?;
    notes.extend(check_manifest_v2(&doc));
    Ok(json!({"name":name,"warnings":notes,"ok":true,"runtime_checked":false}))
}

pub fn doctor_plugin(path: &Path, host: &dyn ManifestHost) -> Result<Value, &'static str> {
    let dirs = if manifest(path).is_some() {
        vec![path.to_owned()]
    } else {
        category(path).ok_or("no plugin manifests")?
    };
    let reports: Vec<_> = dirs
        .iter()
        .map(|p| inspect(p, host).unwrap_or_else(|e| json!({"ok":false,"error":e})))
        .collect();
    Ok(json!({"ok":reports.iter().all(|r| r["ok"]==true),"reports":reports}))
}

#[test]
fn dependency_and_version_warnings_are_independent() {
    let m = json!({"manifest_version":3,"api_version":0,"requires_plugins":[{}],
        "python_dependencies":["a>=1","b<5","c~=2"]});
    assert_eq!(check_manifest_v2(&m).len(), 4);
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Spec {
        type_field ["type"],
    }
}

crate::native::inputs::required! {
    Marker {
        source,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Dep {
        id,
        version_range,
    }
}
