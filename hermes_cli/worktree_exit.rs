//! Interactive end-of-session decision. Cancellation and failed probes retain the tree.
use std::{
    io,
    path::{Path, PathBuf},
    time::Duration,
};

pub const KEEP: &str = "keep";
pub const ARCHIVE: &str = "archive";
pub const DISCARD: &str = "discard";

#[derive(Debug)]
pub struct Worktree {
    pub path: PathBuf,
    pub repo_root: PathBuf,
    pub branch: Option<String>,
    pub exit_choice: Option<&'static str>,
}

pub struct Archived {
    pub reference: String,
    pub removed: bool,
    pub reason: Option<String>,
}

pub trait ExitHost {
    fn interactive_tty(&self) -> bool;
    fn is_dir(&self, path: &Path) -> io::Result<bool>;
    fn dirty(&self, tree: &Worktree, timeout: Duration) -> io::Result<bool>;
    fn unpushed(&self, path: &Path, timeout: Duration) -> io::Result<bool>;
    fn live_process(&self, path: &Path, exclude_pid: u32) -> io::Result<bool>;
    fn sleep(&mut self, duration: Duration);
    fn choose(&mut self, state: &str, path: &Path, options: &[&str]) -> io::Result<usize>;
    /// Verify the exact repository, path, branch and approval before any mutation.
    fn authorized(&self, tree: &Worktree, choice: &str) -> bool;
    /// Apply the configured untracked size cap and retention checks before unlocking/removing.
    fn archive_then_remove(
        &mut self,
        tree: &Worktree,
        reason: &str,
        exclude_pid: u32,
    ) -> io::Result<Archived>;
    fn release_lsp_clients(&mut self, path: &Path);
    fn unlock(&mut self, tree: &Worktree) -> io::Result<()>;
    fn force_remove(&mut self, tree: &Worktree, timeout: Duration) -> io::Result<()>;
    fn delete_branch_guarded(&mut self, repo: &Path, branch: &str) -> io::Result<()>;
    fn echo(&mut self, message: &str);
}

pub fn worktree_state(host: &impl ExitHost, tree: &Worktree) -> io::Result<Option<&'static str>> {
    if tree.path.as_os_str().is_empty() || !host.is_dir(&tree.path)? {
        return Ok(None);
    }
    let timeout = Duration::from_secs(10);
    if host.dirty(tree, timeout)? {
        Ok(Some("dirty"))
    } else if host.unpushed(&tree.path, timeout)? {
        Ok(Some("unpushed"))
    } else {
        Ok(None)
    }
}

fn still_in_use(host: &mut impl ExitHost, path: &Path) -> bool {
    let mut grace = Duration::from_secs(5);
    let tick = Duration::from_millis(250);
    loop {
        match host.live_process(path, std::process::id()) {
            Ok(false) => return false,
            Ok(true) if !grace.is_zero() => {
                host.sleep(tick);
                grace = grace.saturating_sub(tick);
            }
            _ => return true,
        }
    }
}

pub fn ask_exit_choice(host: &mut impl ExitHost, tree: Option<&mut Worktree>) -> &'static str {
    let Some(tree) = tree else {
        return KEEP;
    };
    tree.exit_choice = None;
    if !host.interactive_tty() {
        return KEEP;
    }
    let Ok(Some(state)) = worktree_state(host, tree) else {
        return KEEP;
    };
    if still_in_use(host, &tree.path) {
        return KEEP;
    }
    let choice = match host.choose(state, &tree.path, &[KEEP, ARCHIVE, DISCARD]) {
        Ok(1) => ARCHIVE,
        Ok(2) => DISCARD,
        _ => KEEP,
    };
    tree.exit_choice = Some(choice);
    choice
}

pub fn apply_exit_choice(host: &mut impl ExitHost, tree: &mut Worktree) -> bool {
    let Some(choice @ (ARCHIVE | DISCARD)) = tree.exit_choice.take() else {
        return false;
    };
    if !host.authorized(tree, choice) || still_in_use(host, &tree.path) {
        return false;
    }
    let path = tree.path.display();
    if choice == ARCHIVE {
        host.echo(&format!("Archiving {path}"));
        match host.archive_then_remove(tree, "session exit", std::process::id()) {
            Ok(archive) => {
                let reference = archive.reference;
                if archive.removed {
                    host.echo(&format!("Archived {path} at {reference}"));
                } else {
                    let why = archive.reason.as_deref().unwrap_or("?");
                    host.echo(&format!(
                        "Archived {path} at {reference}, retained tree ({why})"
                    ));
                }
                let name = reference.rsplit('/').next().unwrap_or(&reference);
                host.echo(&format!("Restore with amateras worktree restore {name}"));
            }
            Err(error) => host.echo(&format!(
                "Archive failed for {path}, keeping the tree ({error})"
            )),
        }
        return true;
    }
    host.release_lsp_clients(&tree.path);
    let _ = host.unlock(tree);
    if host.force_remove(tree, Duration::from_secs(60)).is_err()
        || !matches!(host.is_dir(&tree.path), Ok(false))
    {
        host.echo(&format!("Could not discard {path}"));
        return true;
    }
    if let Some(branch) = tree.branch.as_deref().filter(|b| !b.is_empty()) {
        if host.delete_branch_guarded(&tree.repo_root, branch).is_err() {
            host.echo("Worktree removed but branch cleanup failed");
            return true;
        }
    }
    host.echo(&format!("Discarded {path}"));
    true
}

crate::native::inputs::fields! {
    @module result_inputs;
    Info {
        branch,
        path => "",
        repo_root => "",
    }
}

crate::native::inputs::required! {
    Info {
        path,
        repo_root,
    }
}

crate::native::inputs::edits! {
    Info {
        pop_exit_choice remove ["exit_choice"] => null,
    }
}

crate::native::inputs::assign! {
    Info {
        set_exit_choice ["exit_choice"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Host {
        busy: bool,
        removed: bool,
        branch_deleted: bool,
    }

    impl ExitHost for Host {
        fn interactive_tty(&self) -> bool {
            true
        }
        fn is_dir(&self, _: &Path) -> io::Result<bool> {
            Ok(!self.removed)
        }
        fn dirty(&self, _: &Worktree, _: Duration) -> io::Result<bool> {
            Ok(true)
        }
        fn unpushed(&self, _: &Path, _: Duration) -> io::Result<bool> {
            panic!()
        }
        fn live_process(&self, _: &Path, _: u32) -> io::Result<bool> {
            Ok(self.busy)
        }
        fn sleep(&mut self, _: Duration) {}
        fn choose(&mut self, state: &str, _: &Path, _: &[&str]) -> io::Result<usize> {
            assert_eq!(state, "dirty");
            Ok(2)
        }
        fn authorized(&self, _: &Worktree, _: &str) -> bool {
            true
        }
        fn archive_then_remove(&mut self, _: &Worktree, _: &str, _: u32) -> io::Result<Archived> {
            Err(io::Error::other("interrupted"))
        }
        fn release_lsp_clients(&mut self, _: &Path) {}
        fn unlock(&mut self, _: &Worktree) -> io::Result<()> {
            Ok(())
        }
        fn force_remove(&mut self, _: &Worktree, timeout: Duration) -> io::Result<()> {
            assert_eq!(timeout, Duration::from_secs(60));
            self.removed = true;
            Ok(())
        }
        fn delete_branch_guarded(&mut self, _: &Path, _: &str) -> io::Result<()> {
            assert!(self.removed);
            self.branch_deleted = true;
            Ok(())
        }
        fn echo(&mut self, _: &str) {}
    }

    #[test]
    fn busy_and_failed_archives_keep_the_tree_and_discard_is_consumed_once() {
        let mut host = Host {
            busy: true,
            removed: false,
            branch_deleted: false,
        };
        let mut tree = Worktree {
            path: "repo/.worktrees/a".into(),
            repo_root: "repo".into(),
            branch: Some("topic".into()),
            exit_choice: Some(DISCARD),
        };
        assert_eq!(ask_exit_choice(&mut host, Some(&mut tree)), KEEP);
        assert!(!apply_exit_choice(&mut host, &mut tree));
        host.busy = false;
        tree.exit_choice = Some(ARCHIVE);
        assert!(apply_exit_choice(&mut host, &mut tree));
        assert!(!host.removed);
        assert_eq!(ask_exit_choice(&mut host, Some(&mut tree)), DISCARD);
        assert!(apply_exit_choice(&mut host, &mut tree));
        assert!(host.branch_deleted);
        assert!(!apply_exit_choice(&mut host, &mut tree));
    }
}
