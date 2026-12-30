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

#[test]
fn runtime_scope_checks_home_before_loading_and_after_entering() {
    use crate::terminal_backends::terminal_scope::default_terminal_scope;
    use serde_json::json;
    let home = std::env::temp_dir().canonicalize().unwrap();
    let enter = |p: &Path, _: &()| default_terminal_scope(p, &json!({}), &json!({}));
    assert!(prepare_profile_runtime_scope(Path::new("."), |_| panic!(), enter).is_err());
    assert!(prepare_profile_runtime_scope(&home, |_| Ok(()), enter).is_ok());
    assert!(prepare_profile_runtime_scope(
        &home,
        |_| Ok(()),
        |_, handle| enter(home.parent().unwrap(), handle)
    )
    .is_err());
}
