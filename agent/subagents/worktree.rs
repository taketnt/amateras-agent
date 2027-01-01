//! Non-destructive worktree planning. The host owns Git, pins and physical paths.
use super::registry::{Action, Approval, Check, Key};
use serde_json::{json, Value};
use std::path::{Component, Path, PathBuf};
pub const GIT_TIMEOUT: u64 = 30;
#[derive(Debug, PartialEq, Eq)]
pub struct Worktree {
    pub key: Key,
    pub root: PathBuf,
    pub path: PathBuf,
    pub branch: String,
    pub base: String,
}
pub fn plan_worktree(root: &Path, key: &Key, base: &str) -> Check<Worktree> {
    if !key.valid()
        || !root.is_absolute()
        || root
            .components()
            .any(|p| matches!(p, Component::ParentDir | Component::CurDir))
        || key.id.len() > 128
        || !key
            .id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        || !matches!(base.len(), 40 | 64)
        || !base.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err("invalid worktree identity");
    }
    let name = format!("subagent-{}", key.id);
    Ok(Worktree {
        key: key.clone(),
        root: root.into(),
        path: root.join(".worktrees").join(&name),
        branch: format!("amateras-subagent/{name}"),
        base: base.into(),
    })
}
pub struct Inspection {
    pub key: Key,
    pub canonical_root: PathBuf,
    pub canonical_path: PathBuf,
    pub branch: String,
    pub base: String,
    pub commits: Option<u64>,
    pub dirty: Option<bool>,
    pub pinned: bool,
    pub given_back: bool,
}
impl Worktree {
    fn matches(&self, actual: &Inspection) -> bool {
        self.key == actual.key
            && self.root == actual.canonical_root
            && self.path == actual.canonical_path
            && self.branch == actual.branch
            && self.base == actual.base
            && !actual.given_back
            && plan_worktree(&self.root, &self.key, &self.base)
                .is_ok_and(|expected| expected == *self)
    }
    pub fn reattach(&self, actual: &Inspection, gate: &mut impl Approval) -> Check<()> {
        if !self.matches(actual) || !actual.pinned {
            return Err("worktree unavailable");
        }
        gate.approve(&self.key, Action::Reattach(&self.path))
    }
    pub fn finalize(&self, actual: Option<&Inspection>) -> Value {
        let mut payload = json!({"path":self.path,"branch":self.branch,"commits":null,"dirty":null,"pruned":false,"prune_candidate":false});
        if let Some(info) = actual.filter(|v| self.matches(v)) {
            payload["commits"] = json!(info.commits);
            payload["dirty"] = json!(info.dirty);
            if info.commits.is_some() && info.dirty.is_some() {
                payload["prune_candidate"] =
                    json!(!info.pinned && info.commits == Some(0) && info.dirty == Some(false));
                return payload;
            }
        }
        payload["inspection_failed"] = json!(true);
        payload["note"] =
            json!("Worktree inspection incomplete. Preserve the branch and worktree for review.");
        payload
    }
}

crate::native::failure::named! {
    WorktreeUnavailable: ["RuntimeError", "Exception"],
}

crate::native::inputs::fields! {
    Payload {
        branch => "",
        path => "",
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Info {
        base_commit => "",
        repo_root => "",
    }
}

crate::native::inputs::required! {
    Info {
        branch,
        path,
        repo_root,
    }
    Payload {
        archive,
        commits,
        dirty,
    }
    Settings {
        archive_dirty,
        archive_max_file_mb,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Recorded {
        archive,
        commits,
        pruned,
    }
}

crate::native::inputs::assign! {
    Payload {
        set_dirty ["dirty"],
        set_inspection_failed ["inspection_failed"] => true,
        set_note ["note"],
        set_pruned ["pruned"],
    }
}

crate::native::inputs::checks! {
    Recorded {
        has_pruned ["pruned"] truthy,
    }
}
