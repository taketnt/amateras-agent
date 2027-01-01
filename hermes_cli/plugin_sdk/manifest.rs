use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};
pub type Capabilities = BTreeMap<String, Vec<String>>;
type Result<T> = std::result::Result<T, &'static str>;
fn names(v: &Value) -> Result<BTreeSet<String>> {
    v.as_array()
        .ok_or("missing registration list")?
        .iter()
        .map(|s| {
            s.as_str()
                .map(String::from)
                .ok_or("invalid capability name")
        })
        .collect()
}
pub fn capability_lists(recorded: &Value) -> Result<Capabilities> {
    let declared = &recorded["sdk"];
    if !declared.is_object() {
        return Err("module must export an SDK plugin");
    }
    let mut result = BTreeMap::new();
    for kind in ["tools", "hooks", "middleware"] {
        let field = format!("provides_{kind}");
        let mut bound = names(&recorded[kind])?;
        if declared[&field] != json!(bound) {
            return Err("declared capabilities differ from registered items");
        }
        if kind == "tools" {
            bound.extend(names(&recorded["memory_tools"])?);
        }
        result.insert(field, bound.into_iter().collect());
    }
    Ok(result)
}
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
    }
}
pub fn drift(manifest: &Value, expected: &Capabilities) -> Vec<String> {
    ["provides_tools", "provides_hooks", "provides_middleware"]
        .into_iter()
        .filter(|key| {
            let Some(names) = expected.get(*key) else {
                return false;
            };
            match manifest.get(*key) {
                Some(v) => v != &json!(names),
                None => !names.is_empty() || *key == "provides_hooks" && truthy(&manifest["hooks"]),
            }
        })
        .map(String::from)
        .collect()
}
/// Inspect metadata only. Never imports or executes the entrypoint.
pub fn manifest(directory: &Path) -> Result<PathBuf> {
    let regular = |p: &Path| p.symlink_metadata().is_ok_and(|m| m.file_type().is_file());
    if !directory
        .symlink_metadata()
        .is_ok_and(|m| m.file_type().is_dir())
    {
        return Err("regular plugin directory required");
    }
    let paths: Vec<_> = ["plugin.yaml", "plugin.yml"]
        .iter()
        .map(|s| directory.join(s))
        .filter(|p| p.symlink_metadata().is_ok())
        .collect();
    if paths.len() != 1 || !regular(&paths[0]) {
        return Err("expected one regular plugin manifest");
    }
    if !regular(&directory.join("__init__.py")) && !regular(&directory.join("__init__.rs")) {
        return Err("missing regular plugin entry");
    }
    Ok(paths[0].clone())
}
/// A parser that preserves YAML comments and scalar styles is provided by the host.
pub trait ManifestHost {
    fn read_regular(&self, path: &Path) -> Result<Vec<u8>>;
    fn load_yaml(&self, text: &str) -> Result<Value>;
    fn edit_yaml(&self, text: &str, updates: &Capabilities) -> Result<String>;
    fn replace_if_unchanged(&self, path: &Path, original: &[u8], rendered: &[u8]) -> Result<()>;
}
fn decode(original: &[u8]) -> Result<&str> {
    std::str::from_utf8(original.strip_prefix(b"\xef\xbb\xbf").unwrap_or(original))
        .map_err(|_| "manifest is not UTF-8")
}
pub fn render(
    original: &[u8],
    expected: &Capabilities,
    host: &dyn ManifestHost,
) -> Result<Vec<u8>> {
    let text = decode(original)?;
    let before = host.load_yaml(text)?;
    let mut projected = before.as_object().ok_or("expected YAML mapping")?.clone();
    let mut updates = BTreeMap::new();
    for (k, v) in expected {
        if projected.contains_key(k)
            || !v.is_empty()
            || k == "provides_hooks" && projected.contains_key("hooks")
        {
            updates.insert(k.clone(), v.clone());
            projected.insert(k.clone(), json!(v));
        }
    }
    let rendered = host.edit_yaml(text, &updates)?;
    let after = host.load_yaml(&rendered)?;
    if after != Value::Object(projected) || !drift(&after, expected).is_empty() {
        return Err("manifest edit would change author metadata");
    }
    let mut bytes = Vec::new();
    if original.starts_with(b"\xef\xbb\xbf") {
        bytes.extend_from_slice(b"\xef\xbb\xbf");
    }
    if text.contains("\r\n") {
        bytes.extend(rendered.replace("\r\n", "\n").replace('\n', "\r\n").bytes());
    } else {
        bytes.extend(rendered.bytes());
    }
    Ok(bytes)
}
pub fn manifest_command(
    directory: &Path,
    check: bool,
    host: &dyn ManifestHost,
    probe: impl FnOnce(&Value) -> Result<Value>,
) -> Result<Vec<String>> {
    let path = manifest(directory)?;
    let original = host.read_regular(&path)?;
    let parsed = host.load_yaml(decode(&original)?)?;
    if !parsed.is_object() {
        return Err("expected YAML mapping");
    }
    let expected = capability_lists(&probe(&parsed)?)?;
    let changed = drift(&parsed, &expected);
    if manifest(directory)? != path || host.read_regular(&path)? != original {
        return Err("manifest changed during inspection");
    }
    if !changed.is_empty() {
        if check {
            return Err("stale manifest");
        }
        host.replace_if_unchanged(&path, &original, &render(&original, &expected, host)?)?;
    }
    Ok(changed)
}
crate::native::inputs::fields! {
    @module runtime_inputs;
    Manifest {
        hooks,
    }
}

crate::native::inputs::required! {
    Recorded {
        memory_tools,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Data {
        hooks ["hooks"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Recorded {
        sdk,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn memory_tools_added_after_check() {
        let caps=capability_lists(&json!({"sdk":{"provides_tools":["b"],"provides_hooks":[],"provides_middleware":[]},"tools":["b","b"],"hooks":[],"middleware":[],"memory_tools":["a"]})).unwrap();
        assert_eq!(caps["provides_tools"], ["a", "b"]);
        assert_eq!(
            drift(&json!({"hooks":["old"]}), &caps),
            ["provides_tools", "provides_hooks"]
        );
    }
}
