//! Lifecycle for chat worktrees. All git operations and user choices stay with the launcher.
use crate::persistence::{
    authority::bindings::SessionBindingRepository, conversation::sessions::SessionRepository,
    core::identity::SessionId,
};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Worktree {
    pub path: PathBuf,
    pub branch: String,
    pub repo_root: PathBuf,
    pub base: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExitChoice {
    Auto,
    Keep,
    Archive,
    Discard,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Removed,
    Retained,
    Archived,
    Discarded,
}

pub trait WorktreeHost {
    fn repo_root(&self) -> Option<PathBuf>;
    /// Only prune stale worktrees after checking retention records and live users.
    fn prune_stale(&mut self, root: &Path) -> Result<(), String>;
    fn schedule_pack_maintenance(&mut self, root: &Path);
    fn resolve_shortfall(&mut self, root: &Path) -> Result<bool, String>;
    /// Create a locked checkout and record the profile retention store before returning.
    fn setup_locked(&mut self, root: &Path) -> Result<Worktree, String>;
    fn is_directory(&self, path: &Path) -> bool;
    fn exists(&self, path: &Path) -> bool;
    /// Restore a previously recorded tree at the same path, using the original branch if available.
    fn recreate_recorded(&mut self, cwd: &Path, session: &SessionId) -> Option<PathBuf>;
    fn ask_exit_choice(&mut self, tree: &Worktree) -> ExitChoice;
    fn apply_confirmed_choice(
        &mut self,
        tree: &Worktree,
        choice: ExitChoice,
    ) -> Result<bool, String>;
    fn pending(&self, path: &Path) -> Result<bool, String>;
    fn still_in_use(&self, path: &Path) -> Result<bool, String>;
    fn still_served(&self, path: &Path) -> Result<bool, String>;
    /// Under a lock revalidate idle status, branch reachability, cleanliness and pushed commits.
    fn cleanup_idle_clean(&mut self, tree: &Worktree) -> Result<(), String>;
    fn retain_for_session(&mut self, tree: &Worktree, session: &SessionId) -> Result<(), String>;
    fn notice(&mut self, text: &str);
}
pub fn create(host: &mut impl WorktreeHost) -> Option<Worktree> {
    let root = host.repo_root()?;
    let result = (|| -> Result<Option<Worktree>, String> {
        host.prune_stale(&root)?;
        host.schedule_pack_maintenance(&root);
        if !host.resolve_shortfall(&root)? {
            return Ok(None);
        }
        host.setup_locked(&root).map(Some)
    })();
    match result {
        Ok(tree) => tree,
        Err(e) => {
            host.notice(&format!("Failed to create the session worktree: {e}"));
            None
        }
    }
}
pub fn frozen_cwd(bindings: &impl SessionBindingRepository, id: &SessionId) -> Option<PathBuf> {
    let receipt = bindings.receipt(id).ok()?;
    receipt
        .policy
        .get("cwd")?
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
}
pub fn restore(
    host: &mut impl WorktreeHost,
    bindings: &impl SessionBindingRepository,
    sessions: &impl SessionRepository,
    id: &SessionId,
) -> Option<PathBuf> {
    let cwd = frozen_cwd(bindings, id).or_else(|| {
        let stored = sessions.get(id.clone()).ok()??.cwd?;
        let path = stored.trim();
        (!path.is_empty()).then(|| PathBuf::from(path))
    })?;
    if host.is_directory(&cwd) {
        return None;
    }
    host.recreate_recorded(&cwd, id).filter(|path| *path == cwd)
}
fn remove_idle_clean(host: &mut impl WorktreeHost, tree: &Worktree) -> bool {
    let p = &tree.path;
    if p.as_os_str().is_empty()
        || !host.is_directory(p)
        || host.pending(p).unwrap_or(true)
        || host.still_in_use(p).unwrap_or(true)
        || host.still_served(p).unwrap_or(true)
    {
        return false;
    }
    host.cleanup_idle_clean(tree).is_ok() && !host.exists(p)
}
pub fn finish(
    host: &mut impl WorktreeHost,
    tree: &Worktree,
    session: Option<&SessionId>,
    ask: bool,
) -> Result<Outcome, String> {
    let choice = if ask {
        host.ask_exit_choice(tree)
    } else {
        ExitChoice::Auto
    };
    match choice {
        ExitChoice::Archive | ExitChoice::Discard => {
            if host.apply_confirmed_choice(tree, choice)? {
                return Ok(if choice == ExitChoice::Archive {
                    Outcome::Archived
                } else {
                    Outcome::Discarded
                });
            }
        }
        ExitChoice::Auto if remove_idle_clean(host, tree) => return Ok(Outcome::Removed),
        _ => {}
    }
    if let Some(id) = session.filter(|s| !s.0.is_empty()) {
        host.retain_for_session(tree, id)?;
    }
    host.notice(&format!(
        "Worktree retained for this session: {}",
        tree.path.display()
    ));
    Ok(Outcome::Retained)
}
crate::native::inputs::fields! {
    @module runtime_inputs;
    WtInfo {
        path,
    }
}

crate::native::inputs::required! {
    Info {
        path,
        repo_root,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Busy {
        retained: bool,
    }
    impl WorktreeHost for Busy {
        fn repo_root(&self) -> Option<PathBuf> {
            None
        }
        fn prune_stale(&mut self, _: &Path) -> Result<(), String> {
            unreachable!()
        }
        fn schedule_pack_maintenance(&mut self, _: &Path) {
            unreachable!()
        }
        fn resolve_shortfall(&mut self, _: &Path) -> Result<bool, String> {
            unreachable!()
        }
        fn setup_locked(&mut self, _: &Path) -> Result<Worktree, String> {
            unreachable!()
        }
        fn is_directory(&self, _: &Path) -> bool {
            true
        }
        fn exists(&self, _: &Path) -> bool {
            true
        }
        fn recreate_recorded(&mut self, _: &Path, _: &SessionId) -> Option<PathBuf> {
            None
        }
        fn ask_exit_choice(&mut self, _: &Worktree) -> ExitChoice {
            unreachable!()
        }
        fn apply_confirmed_choice(&mut self, _: &Worktree, _: ExitChoice) -> Result<bool, String> {
            unreachable!()
        }
        fn pending(&self, _: &Path) -> Result<bool, String> {
            Ok(false)
        }
        fn still_in_use(&self, _: &Path) -> Result<bool, String> {
            Ok(false)
        }
        fn still_served(&self, _: &Path) -> Result<bool, String> {
            Err("unknown".into())
        }
        fn cleanup_idle_clean(&mut self, _: &Worktree) -> Result<(), String> {
            panic!("ownership not verified")
        }
        fn retain_for_session(&mut self, _: &Worktree, _: &SessionId) -> Result<(), String> {
            self.retained = true;
            Ok(())
        }
        fn notice(&mut self, _: &str) {}
    }
    #[test]
    fn uncertain_liveness_keeps_checkout() {
        let mut host = Busy { retained: false };
        let tree = Worktree {
            path: "work".into(),
            branch: "b".into(),
            repo_root: "repo".into(),
            base: "main".into(),
        };
        assert_eq!(
            finish(&mut host, &tree, Some(&SessionId::from("s")), false),
            Ok(Outcome::Retained)
        );
        assert!(host.retained);
    }
}
