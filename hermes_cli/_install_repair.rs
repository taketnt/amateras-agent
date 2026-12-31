//! Explicitly gated repair of user-owned Windows CLI launchers and PATH.
use std::collections::BTreeSet;

pub const WINDOWS_BIN_LAUNCHERS: &[&str] = &["amateras", "amateras-acp"];

pub fn normalize_windows_path(raw: &str) -> String {
    raw.replace('/', "\\").trim_end_matches('\\').to_lowercase()
}

fn safe_dir(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() > 3
        && bytes[0].is_ascii_alphabetic()
        && path.get(1..3) == Some(":\\")
        && !path.chars().any(char::is_control)
        && !path.contains([';', '"', '%'])
        && path[3..]
            .split('\\')
            .all(|s| !matches!(s, "" | "." | "..") && !s.contains(':'))
}

fn managed(root: &str, home: &str) -> bool {
    let root = normalize_windows_path(root);
    let home = normalize_windows_path(home);
    safe_dir(&root) && safe_dir(&home) && root.rsplit_once('\\').is_some_and(|(p, _)| p == home)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Launcher {
    Valid,
    Missing,
    StaleOwned,
    Foreign,
}

pub trait WindowsInstall {
    fn windows(&self) -> bool;
    fn launcher(&self, dir: &str, name: &str) -> Launcher;
    fn owns_user_path(&self, home: &str) -> bool;
    fn expand_path_only(&self, entry: &str) -> String;
    fn read_user_path(&self) -> Option<(Vec<String>, u32)>;
    fn authorize(&self, operation: &str, target: &str) -> bool;
    /// Verify the packaged Rust binary and refuse foreign files or reparse points.
    fn stage_verified(&mut self, root: &str, target: &str, name: &str) -> bool;
    fn replace_user_path_if_unchanged(&mut self, old: &[String], new: &[String], kind: u32)
        -> bool;
}

pub fn ensure_windows_bin_launchers(
    host: &mut impl WindowsInstall,
    root: &str,
    home: &str,
    entries: &[String],
) -> Vec<String> {
    let mut restored = Vec::new();
    if !host.windows() || !safe_dir(&normalize_windows_path(root)) {
        return restored;
    }
    let mut targets = Vec::new();
    if managed(root, home) {
        targets.push(format!(r"{}\bin", home.trim_end_matches(['\\', '/'])));
    }
    let legacy = format!(r"{}\bin", root.trim_end_matches(['\\', '/']));
    if entries.iter().any(|e| {
        normalize_windows_path(&host.expand_path_only(e)) == normalize_windows_path(&legacy)
    }) {
        targets.push(legacy);
    }
    for dir in targets {
        for &name in WINDOWS_BIN_LAUNCHERS {
            if !matches!(
                host.launcher(&dir, name),
                Launcher::Missing | Launcher::StaleOwned
            ) {
                continue;
            }
            let file = format!(r"{dir}\{name}.exe");
            if host.authorize("stage-launcher", &file)
                && host.stage_verified(root, &dir, name)
                && host.launcher(&dir, name) == Launcher::Valid
            {
                restored.push(file);
            }
        }
    }
    restored
}

pub fn migrated_entries(
    root: &str,
    home: &str,
    entries: &[String],
    expand: impl Fn(&str) -> String,
) -> Option<Vec<String>> {
    if !managed(root, home) {
        return None;
    }
    let old = normalize_windows_path(root);
    let legacy = BTreeSet::from([format!(r"{old}\bin"), format!(r"{old}\venv\scripts")]);
    let target = format!(r"{}\bin", home.trim_end_matches(['\\', '/']));
    let key = normalize_windows_path(&target);
    let mut present = false;
    let mut kept = Vec::new();
    for entry in entries {
        let value = normalize_windows_path(&expand(entry));
        if legacy.contains(&value) {
            continue;
        }
        present |= value == key;
        kept.push(entry.clone());
    }
    if !present {
        kept.insert(0, target);
    }
    Some(kept)
}

pub fn migrate_windows_bin_path(host: &mut impl WindowsInstall, root: &str, home: &str) -> bool {
    if !host.windows() || !managed(root, home) || !host.owns_user_path(home) {
        return false;
    }
    let canonical = format!(r"{}\bin", home.trim_end_matches(['\\', '/']));
    ensure_windows_bin_launchers(host, root, home, &[]);
    if !WINDOWS_BIN_LAUNCHERS
        .iter()
        .all(|n| host.launcher(&canonical, n) == Launcher::Valid)
    {
        return false;
    }
    let Some((entries, kind @ (1 | 2))) = host.read_user_path() else {
        return false;
    };
    let Some(next) = migrated_entries(root, home, &entries, |s| host.expand_path_only(s)) else {
        return false;
    };
    entries == next
        || (host.authorize("migrate-user-path", home)
            && host.owns_user_path(home)
            && host.replace_user_path_if_unchanged(&entries, &next, kind))
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("PATH", InputType::Text, None)]
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_raw_unrelated_entries_and_normalizes_only_for_comparison() {
        let entries = vec![
            "C:/APP/agent/BIN/".into(),
            "%OTHER%".into(),
            r"C:\app\agent\venv\Scripts".into(),
        ];
        let result = migrated_entries(r"C:\app\agent", r"C:\app", &entries, str::to_owned).unwrap();
        assert_eq!(result, [r"C:\app\bin", "%OTHER%"]);
        assert_eq!(
            migrated_entries(r"C:\app\agent", r"C:\app", &result, str::to_owned).unwrap(),
            result
        );
    }

    #[test]
    fn refuses_foreign_checkout() {
        assert!(migrated_entries(r"D:\other\agent", r"C:\app", &[], str::to_owned).is_none());
    }
}
