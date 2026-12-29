//! Handoff into a freshly created worktree. The host owns all workspace changes.
use std::path::Path;

pub enum MoveError {
    Gateway(String),
    LocalDirectory(String),
    DirectoryAfterGatewayMove(String),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Notice<'a> {
    Busy,
    EnterFailed(&'a str),
    ProcessBehind(&'a Path, &'a str),
    CleanupFailed(&'a str),
}

pub trait WorktreeHost {
    type Tree: Clone;
    fn path(tree: &Self::Tree) -> &Path;
    fn move_cli_workspace(&mut self, tree: &Self::Tree) -> Result<(), MoveError>;
    fn active(&self) -> Option<Self::Tree>;
    fn restore_active(&mut self, previous: Option<Self::Tree>);
    fn cleanup_fresh(&mut self, tree: &Self::Tree) -> Result<(), String>;
    fn notice(&mut self, notice: Notice<'_>);
}

pub fn enter_new_worktree<H: WorktreeHost>(host: &mut H, fresh: &H::Tree) -> bool {
    match host.move_cli_workspace(fresh) {
        Ok(()) => true,
        Err(MoveError::Gateway(reason)) => {
            host.notice(if reason == "session_busy" {
                Notice::Busy
            } else {
                Notice::EnterFailed(&reason)
            });
            let previous = host.active();
            let result = host.cleanup_fresh(fresh);
            host.restore_active(previous);
            if let Err(err) = result {
                host.notice(Notice::CleanupFailed(&err));
            }
            false
        }
        Err(MoveError::LocalDirectory(error)) => {
            host.notice(Notice::EnterFailed(&error));
            false
        }
        Err(MoveError::DirectoryAfterGatewayMove(error)) => {
            host.notice(Notice::ProcessBehind(H::path(fresh), &error));
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    struct Host {
        active: Option<PathBuf>,
        failure: Option<MoveError>,
        cleanups: usize,
        busy: bool,
    }

    impl WorktreeHost for Host {
        type Tree = PathBuf;
        fn path(tree: &PathBuf) -> &Path {
            tree.as_path()
        }
        fn move_cli_workspace(&mut self, _: &PathBuf) -> Result<(), MoveError> {
            self.failure.take().map_or(Ok(()), Err)
        }
        fn active(&self) -> Option<PathBuf> {
            self.active.clone()
        }
        fn restore_active(&mut self, old: Option<PathBuf>) {
            self.active = old;
        }
        fn cleanup_fresh(&mut self, fresh: &PathBuf) -> Result<(), String> {
            assert_eq!(fresh.as_path(), Path::new("fresh"));
            self.active = None;
            self.cleanups += 1;
            Err("unavailable".into())
        }
        fn notice(&mut self, notice: Notice<'_>) {
            self.busy |= notice == Notice::Busy;
        }
    }

    #[test]
    fn refuse_only_the_new_tree_and_distinguish_process_failure() {
        let fresh = PathBuf::from("fresh");
        let mut host = Host {
            active: Some("previous".into()),
            failure: Some(MoveError::Gateway("session_busy".into())),
            cleanups: 0,
            busy: false,
        };
        assert!(!enter_new_worktree(&mut host, &fresh));
        assert!(host.busy);
        assert_eq!(host.active.as_deref(), Some(Path::new("previous")));
        host.failure = Some(MoveError::LocalDirectory("denied".into()));
        assert!(!enter_new_worktree(&mut host, &fresh));
        host.failure = Some(MoveError::DirectoryAfterGatewayMove("denied".into()));
        assert!(enter_new_worktree(&mut host, &fresh));
        assert_eq!(host.cleanups, 1);
    }
}
