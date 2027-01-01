//! Update commit point and durable recovery obligations, scoped to one authorized run.
use super::update_cmd_git::{head_and_branch, is_object_id};
use super::update_cmd_pause_gate::{checkout_move, Bounds, PauseRecord, Token};
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checkout {
    pub head: String,
    pub branch: String,
}

impl Checkout {
    pub fn read(root: &Path) -> Result<Self, String> {
        let (head, branch) = head_and_branch(root)?;
        Ok(Self { head, branch })
    }
}

pub fn checkout_untouched(
    start: &Checkout,
    current: &Checkout,
    stash_pending: bool,
    interrupted: bool,
) -> bool {
    !stash_pending
        && !interrupted
        && is_object_id(&start.head)
        && !start.branch.is_empty()
        && start == current
}

pub fn tree_whole_at(status: &Value, sha: &str) -> bool {
    is_object_id(sha)
        && status["head"] == sha
        && status["tracked"] == false
        && status["conflicted"] == false
        && status["in_progress"] == false
}

pub fn debt_sha_for_move<'a>(start: &str, pre: &'a str, target: &'a str) -> &'a str {
    if !start.is_empty() && start != pre {
        pre
    } else {
        target
    }
}

pub struct TreeMove<'a> {
    pub pre: &'a Checkout,
    pub target: &'a str,
    pub stash: Option<&'a str>,
    pub rollback: Option<&'a str>,
    pub index_lock: &'a str,
}

impl TreeMove<'_> {
    pub fn marker(&self, pid: u32) -> Result<String, String> {
        if pid == 0
            || !is_object_id(&self.pre.head)
            || !is_object_id(self.target)
            || self.stash.is_some_and(|s| !is_object_id(s))
            || self
                .rollback
                .is_some_and(|s| !matches!(s, "branch" | "detach"))
            || (self.rollback == Some("branch") && self.pre.branch == "HEAD")
            || self.index_lock.chars().any(char::is_control)
            || self.pre.branch.is_empty()
            || self.pre.branch.chars().any(char::is_whitespace)
            || self.pre.branch.chars().any(char::is_control)
        {
            return Err("invalid tree move".into());
        }
        let mut text = format!(
            "pid={pid}\npre={}\ntarget={}\nstash={}\nindex_lock={}\n",
            self.pre.head,
            self.target,
            self.stash.unwrap_or_default(),
            self.index_lock
        );
        if let Some(rollback) = self.rollback {
            let branch = if self.pre.branch == "HEAD" {
                String::new()
            } else {
                format!("refs/heads/{}", self.pre.branch)
            };
            text.push_str(&format!("rollback={rollback}\nref={branch}\n"));
        }
        Ok(text)
    }
}

pub trait CommitHost {
    fn current(&self, root: &Path) -> Result<Checkout, String>;
    /// Verify local project ownership, the target object and compatibility of the Rust build.
    fn preflight(&self, root: &Path, step: &TreeMove<'_>) -> Result<(), String>;
    fn authorize(&self, root: &Path, step: &TreeMove<'_>) -> bool;
    fn pause_and_claim(&mut self, root: &Path, listener_only: bool) -> Result<bool, String>;
    fn rollback_pause(&mut self, root: &Path);
    /// Snapshot originals on first use. Re-arm only if ownership has not changed.
    fn arm_obligations(&mut self, root: &Path, owner: &str, debt: &str) -> Result<(), String>;
    fn restore_owned_obligations(&mut self, root: &Path, owner: &str) -> Result<(), String>;
    /// Publish a durable marker exclusively, together with the owner's recovery material.
    fn arm_tree_move(&mut self, root: &Path, owner: &str, marker: &str) -> Result<(), String>;
    /// Recheck the owner, pause, previous commit, branch and lock identity atomically.
    fn move_verified(
        &mut self,
        root: &Path,
        owner: &str,
        step: &TreeMove<'_>,
    ) -> Result<(), String>;
    fn inspect(&self, root: &Path) -> Result<Value, String>;
    fn clear_owned_marker(&mut self, root: &Path, owner: &str) -> Result<(), String>;
    fn recover_if_owned(&mut self, root: &Path, owner: &str) -> Result<bool, String>;
}

pub struct UpdateAttempt {
    root: PathBuf,
    owner: String,
    start: Checkout,
    armed: bool,
    pending: bool,
}

impl UpdateAttempt {
    pub fn begin_update_attempt(
        root: &Path,
        owner: &str,
        host: &impl CommitHost,
    ) -> Result<Self, String> {
        if !root.is_absolute() || owner.trim().is_empty() || owner.chars().any(char::is_control) {
            return Err("invalid update scope".into());
        }
        let start = host.current(root)?;
        if !is_object_id(&start.head) || start.branch.is_empty() {
            return Err("invalid initial revision".into());
        }
        Ok(Self {
            root: root.to_owned(),
            owner: owner.into(),
            start,
            armed: false,
            pending: false,
        })
    }

    pub fn past_commit_point(&self) -> bool {
        self.armed
    }

    pub fn disarm_commit_obligations(&mut self, host: &mut impl CommitHost) -> Result<(), String> {
        if !self.armed {
            return Ok(());
        }
        if self.pending {
            return Err("recovery pending".into());
        }
        let current = host.current(&self.root)?;
        if current != self.start {
            if is_object_id(&current.head) {
                host.arm_obligations(&self.root, &self.owner, &current.head)?;
            }
            return Err("checkout moved, completion remains due".into());
        }
        host.restore_owned_obligations(&self.root, &self.owner)?;
        self.armed = false;
        Ok(())
    }

    pub fn arm_commit_point(
        &mut self,
        host: &mut impl CommitHost,
        step: &TreeMove<'_>,
        listener_only: bool,
    ) -> Result<(), String> {
        if self.pending {
            return Err("earlier move unresolved".into());
        }
        let marker = step.marker(std::process::id())?;
        if &host.current(&self.root)? != step.pre || !host.authorize(&self.root, step) {
            return Err("checkout changed or update denied".into());
        }
        host.preflight(&self.root, step)?;
        match host.pause_and_claim(&self.root, listener_only) {
            Ok(true) => {}
            result => {
                host.rollback_pause(&self.root);
                return Err(result.err().unwrap_or_else(|| "update cancelled".into()));
            }
        }
        let debt = debt_sha_for_move(&self.start.head, &step.pre.head, step.target);
        self.armed = true;
        if let Err(e) = host
            .arm_obligations(&self.root, &self.owner, debt)
            .and_then(|_| host.arm_tree_move(&self.root, &self.owner, &marker))
        {
            self.disarm_commit_obligations(host)?;
            host.rollback_pause(&self.root);
            return Err(e);
        }
        self.pending = true;
        Ok(())
    }

    pub fn perform_move(
        &mut self,
        host: &mut impl CommitHost,
        step: &TreeMove<'_>,
        token: &mut Token,
        record: &mut impl PauseRecord,
    ) -> Result<(), String> {
        if token.pause_id.is_empty()
            || record
                .tree_state()
                .is_none_or(|s| s.pre_sha != step.pre.head)
        {
            return Err("unverified pause baseline".into());
        }
        self.arm_commit_point(host, step, false)?;
        let mut bounds = Bounds::default();
        bounds.targets.insert(step.target.into());
        checkout_move(token, bounds, record, |whole| {
            host.move_verified(&self.root, &self.owner, step)?;
            *whole = tree_whole_at(&host.inspect(&self.root)?, step.target);
            if !*whole {
                return Err("incomplete checkout move".into());
            }
            Ok(())
        })?;
        host.clear_owned_marker(&self.root, &self.owner)?;
        self.pending = false;
        host.arm_obligations(&self.root, &self.owner, step.target)
    }

    pub fn settle_failed_tree_move(&mut self, host: &mut impl CommitHost) -> Result<bool, String> {
        if !self.pending || !host.recover_if_owned(&self.root, &self.owner)? {
            return Ok(false);
        }
        self.pending = false;
        if host.current(&self.root)? == self.start {
            self.disarm_commit_obligations(host)?;
        }
        Ok(true)
    }
}

crate::native::inputs::required! {
    Declared {
        update_startup_files ["update-startup-files"],
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Declared {
        update_startup_files ["update-startup-files"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn debt_survives_intermediate_move() {
        assert_eq!(debt_sha_for_move("a", "b", "c"), "b");
        assert_eq!(debt_sha_for_move("a", "a", "c"), "c");
        let sha = "1".repeat(40);
        let status = json!({"head":sha,"tracked":false,"conflicted":false,"in_progress":false});
        assert!(tree_whole_at(&status, &sha));
        assert!(!tree_whole_at(&Value::Null, &sha));
    }

    #[test]
    fn markers_cannot_inject_fields() {
        let pre = Checkout {
            head: "1".repeat(40),
            branch: "main".into(),
        };
        let target = "2".repeat(40);
        let mut step = TreeMove {
            pre: &pre,
            target: &target,
            stash: None,
            rollback: Some("branch"),
            index_lock: "",
        };
        assert!(step.marker(123).unwrap().contains("ref=refs/heads/main\n"));
        let record =
            super::super::_early_recovery::Marker::parse(&step.marker(123).unwrap()).unwrap();
        assert_eq!(record.rollback.as_deref(), Some("branch"));
        assert_eq!(record.named_ref.as_deref(), Some("refs/heads/main"));
        step.index_lock = "bad\npid=0";
        assert!(step.marker(123).is_err());
        assert!(!checkout_untouched(&pre, &pre, true, false));
    }
}
