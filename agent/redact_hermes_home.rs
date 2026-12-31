use std::path::Path;
pub fn is_home_config(path: &Path, homes: &[&Path]) -> bool {
    if !path.is_absolute() || path.file_name().is_none_or(|s| s != "config.yaml") {
        return false;
    }
    let Some(dir) = path.parent() else {
        return false;
    };
    homes.iter().any(|home|home.is_absolute()&&(dir.starts_with(home)||matches!((dir.canonicalize(),home.canonicalize()),(Ok(d),Ok(h)) if d.starts_with(&h))))
}
