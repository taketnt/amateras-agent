//! Listing preferences captured before the host starts switching profiles.
//! This filter is not a tenant authorization boundary.
use std::path::Path;
use std::sync::RwLock;

static LAUNCH_PROFILE: RwLock<Option<String>> = RwLock::new(None);

fn launch_profile(home: &Path, root: &Path) -> Option<String> {
    let home = home.canonicalize().unwrap_or_else(|_| home.to_owned());
    let root = root.canonicalize().unwrap_or_else(|_| root.to_owned());
    if home == root || home.parent()?.file_name()? != "profiles" {
        return None;
    }
    let name = home.file_name()?.to_str()?;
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
