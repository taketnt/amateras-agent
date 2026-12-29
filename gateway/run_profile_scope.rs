//! Runtime policy is passed by value. No mutation of process-wide environment.
use crate::terminal_backends::terminal_scope::TerminalScope;
use std::path::Path;

/// S is a host-owned local handle. Load and enter only the verified profile home.
pub fn prepare_profile_runtime_scope<S>(
    profile_home: &Path,
    load_secrets: impl FnOnce(&Path) -> Result<S, String>,
    enter_scope: impl FnOnce(&Path, &S) -> Result<TerminalScope, String>,
) -> Result<(S, TerminalScope), String> {
    if !profile_home.is_absolute()
        || profile_home.canonicalize().ok().as_deref() != Some(profile_home)
        || !profile_home.is_dir()
    {
        return Err("invalid runtime home".into());
    }
    let handle = load_secrets(profile_home)?;
    let scope = enter_scope(profile_home, &handle)?;
    if scope.home() != profile_home {
        return Err("terminal profile mismatch".into());
    }
    Ok((handle, scope))
}
