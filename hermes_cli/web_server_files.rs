use std::path::{Component, Path, PathBuf};
pub fn valid_workspace_key(key: &str) -> bool {
    key.len() == 16
        && key
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}
/// Resolve an existing entry for inspection. The opener must recheck ownership at open time.
pub fn existing_under(root: &Path, relative: &Path) -> Result<PathBuf, u16> {
    if !root.is_absolute()
        || relative.as_os_str().is_empty()
        || relative
            .components()
            .any(|p| !matches!(p, Component::Normal(_)))
    {
        return Err(403);
    }
    let root = root.canonicalize().map_err(|_| 404u16)?;
    let path = root.join(relative).canonicalize().map_err(|_| 404u16)?;
    if path == root || !path.starts_with(&root) {
        return Err(403);
    }
    Ok(path)
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("AMATERAS_HOME", InputType::Text, None)]
};

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct ManagedFilesPolicy {
        default_path: std::path::PathBuf,
        locked_root: Option<std::path::PathBuf>,
        can_change_path: bool,
    }
}

crate::native::patterns::compiled!(WORKSPACE_KEY_PATTERN, r#"\A(?:^[0-9a-f]{16}$)\z"#);

crate::native::inputs::fields! {
    @module runtime_inputs;
    Overrides {
        cwd,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Overrides {
        workspace_key,
    }
}
