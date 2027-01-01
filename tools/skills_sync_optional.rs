use super::skills_hub_models::Files;
pub fn runtime_cache(path: &str, files: &Files) -> bool {
    let mut parts = path.rsplit('/');
    let name = parts.next().unwrap_or("");
    parts.any(|p| {
        matches!(
            p,
            "__pycache__" | ".pytest_cache" | ".mypy_cache" | ".ruff_cache"
        )
    }) || ((name.ends_with(".pyc") || name.ends_with(".pyo"))
        && files.contains_key(&path[..path.len() - 1]))
}
pub fn tracked_files(files: &Files) -> Files {
    files
        .iter()
        .filter(|(p, _)| !runtime_cache(p, files))
        .map(|(p, v)| (p.clone(), v.clone()))
        .collect()
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        install_path,
    }
}

crate::native::inputs::edits! {
    Data {
        setdefault_installed insert ["installed"] => {},
    }
}
