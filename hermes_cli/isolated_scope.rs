//! Listing preferences captured before the host starts switching profiles.
//! This filter is not a tenant authorization boundary.
use std::path::Path;
use std::sync::RwLock;

static LAUNCH_PROFILE: RwLock<Option<String>> = RwLock::new(None);

fn launch_profile(home: &Path, root: &Path) -> Option<String> {
    use crate::persistence::core::context::canonical_dir;
    let home = canonical_dir(home).ok()?;
    let root = canonical_dir(root).ok()?;
    if home == root {
        return None;
    }
    let name =
        if let Some(owner) = super::gateway_runtime_multiplex::multiplexer_root_for(&home, &root) {
            home.strip_prefix(owner.join("profiles"))
                .ok()?
                .iter()
                .next()?
                .to_str()?
        } else if home.parent()?.ends_with("profiles") {
            home.file_name()?.to_str()?
        } else {
            return None;
        };
    (!name.starts_with('.')).then(|| name.to_owned())
}

pub fn record_launch_scope(
    isolated: bool,
    desktop_owned: bool,
    process_home: &Path,
    default_root: &Path,
) -> Option<String> {
    let profile = if isolated && !desktop_owned {
        launch_profile(process_home, default_root)
    } else {
        None
    };
    *LAUNCH_PROFILE.write().unwrap_or_else(|e| e.into_inner()) = profile.clone();
    profile
}

pub fn isolated_launch_profile() -> Option<String> {
    LAUNCH_PROFILE
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

pub fn scope_to_launch_profile<T>(
    items: impl IntoIterator<Item = T>,
    name_of: impl Fn(&T) -> &str,
) -> Vec<T> {
    let scope = isolated_launch_profile();
    items
        .into_iter()
        .filter(|item| match scope.as_deref() {
            Some(name) => name_of(item) == name,
            None => true,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_home_recovers_visible_profile() {
        let root = Path::new("/app");
        assert_eq!(
            launch_profile(&root.join("profiles/Primary/tmp/../history"), root).as_deref(),
            Some("Primary")
        );
        assert_eq!(launch_profile(&root.join("profiles/.tmp"), root), None);
        assert_eq!(
            launch_profile(&root.join("profiles/primary/../.."), root),
            None
        );
    }

    #[test]
    fn named_default_is_distinct_from_root_and_desktop_resets_scope() {
        let root = Path::new("fixture/.amateras");
        let home = root.join("profiles/default");
        assert_eq!(launch_profile(root, root), None);
        assert_eq!(launch_profile(&root.join("profiles/.tmp"), root), None);
        record_launch_scope(true, false, &home, root);
        let names = ["other", "default"];
        assert_eq!(scope_to_launch_profile(names, |s| *s), vec!["default"]);
        assert_eq!(record_launch_scope(true, true, &home, root), None);
        assert_eq!(scope_to_launch_profile(names, |s| *s), names);
    }
}
