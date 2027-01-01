//! Free space check for a new worktree. Measurements never fetch missing objects.
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

const GB: u64 = 1024 * 1024 * 1024;
const UNKNOWN_BLOB_BYTES: u64 = 64 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub struct WorktreeSpaceShortfall {
    pub path: PathBuf,
    pub free_bytes: u64,
    pub checkout_bytes: u64,
    pub floor_bytes: u64,
}

impl WorktreeSpaceShortfall {
    pub fn need_bytes(&self) -> u64 {
        self.floor_bytes
            .saturating_add(self.checkout_bytes.saturating_mul(2))
    }

    pub fn as_detail(&self) -> Value {
        json!({
            "path": self.path.to_string_lossy(),
            "free_bytes": self.free_bytes,
            "checkout_bytes": self.checkout_bytes,
            "floor_bytes": self.floor_bytes,
            "need_bytes": self.need_bytes(),
        })
    }
}

pub fn floor_bytes(config: &Value) -> u64 {
    let raw = &config["worktree_min_free_gb"];
    let value = match raw {
        Value::String(s) => s.trim().parse::<f64>().ok(),
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        _ => raw.as_f64(),
    };
    (value.filter(|n| n.is_finite()).unwrap_or(2.0) * GB as f64) as u64
}

fn existing_dir(repo: &Path) -> PathBuf {
    let mut path = repo.join(".worktrees");
    while !path.is_dir() && path.pop() {}
    if path.as_os_str().is_empty() {
        path.push(".");
    }
    path
}

pub fn checkout_bytes(output: &str) -> u64 {
    let (mut known, mut count, mut unknown) = (0u64, 0u64, 0u64);
    for entry in output.split('\0') {
        let header = entry.split('\t').next().unwrap_or_default();
        let fields: Vec<_> = header.split_ascii_whitespace().collect();
        if let [_, "blob", _, size] = fields.as_slice() {
            if let Ok(n) = size.parse::<u64>() {
                count += 1;
                known = known.saturating_add(n);
            } else {
                unknown += 1;
            }
        }
    }
    let mean = known.checked_div(count).unwrap_or(UNKNOWN_BLOB_BYTES);
    known.saturating_add(unknown.saturating_mul(mean))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Free,
    Anyway,
    Cancel,
}

pub trait SpaceHost {
    fn config(&self) -> &Value;
    fn free_bytes(&mut self, path: &Path) -> Option<u64>;
    fn local_git(&mut self, repo: &Path, args: &[&str], timeout: Duration) -> Option<String>;
    fn main_thread_tty(&self) -> bool;
    fn print(&mut self, text: &str);
    /// Cancel on errors, escape, interruption or no selection.
    fn choose(&mut self, description: &str, default: Choice) -> Choice;
    /// Only after explicit confirmation. Return false on refusal or failure.
    fn prune_emergency(&mut self, repo: &Path) -> bool;
}

pub fn worktree_space_shortfall(
    host: &mut impl SpaceHost,
    repo: &Path,
    revision: &str,
) -> Option<WorktreeSpaceShortfall> {
    let floor_bytes = floor_bytes(host.config());
    if floor_bytes == 0 {
        return None;
    }
    let path = existing_dir(repo);
    let free_bytes = host.free_bytes(&path)?;
    let checkout_bytes = if free_bytes < floor_bytes {
        0
    } else {
        let args = [
            "--no-lazy-fetch",
            "ls-tree",
            "-r",
            "-l",
            "-z",
            "--end-of-options",
            revision,
        ];
        host.local_git(repo, &args, Duration::from_secs(10))
            .as_deref()
            .map(checkout_bytes)
            .unwrap_or_default()
    };
    let gap = WorktreeSpaceShortfall {
        path,
        free_bytes,
        checkout_bytes,
        floor_bytes,
    };
    (free_bytes < gap.need_bytes()).then_some(gap)
}

fn size(bytes: u64) -> String {
    if bytes >= GB {
        let n = format!("{:.1}", bytes as f64 / GB as f64);
        format!("{} GB", n.trim_end_matches(".0"))
    } else if bytes > 0 {
        format!(
            "{} MB",
            (bytes as f64 / 1_048_576.0).round_ties_even().max(1.0)
        )
    } else {
        "0 MB".into()
    }
}

pub fn shortfall_summary(s: &WorktreeSpaceShortfall) -> String {
    let checkout = if s.checkout_bytes == 0 {
        "Amateras keeps".to_owned()
    } else {
        format!(
            "A new worktree of this repo needs about {}, and Amateras keeps",
            size(s.checkout_bytes)
        )
    };
    format!(
        "Not creating a worktree: {} is on a disk with {} free. {checkout} {} free so sessions and tools can still write.",
        s.path.display(), size(s.free_bytes), size(s.floor_bytes)
    )
}

pub fn shortfall_message(s: &WorktreeSpaceShortfall, selector: &str, anyway: &str) -> String {
    format!(
        "{}\n  - Free space with amateras {selector}worktree prune --emergency (removes dependency folders and idle worktrees).\n  - Disable the margin with amateras {selector}config set worktree_min_free_gb 0\n  - Or {anyway}",
        shortfall_summary(s)
    )
}

pub fn resolve_shortfall(
    host: &mut impl SpaceHost,
    repo: &Path,
    revision: &str,
    selector: &str,
    anyway: &str,
) -> bool {
    let mut gap = worktree_space_shortfall(host, repo, revision);
    while let Some(s) = gap {
        if !host.main_thread_tty() {
            host.print(&shortfall_message(&s, selector, anyway));
            return false;
        }
        let message = shortfall_message(&s, selector, "run amateras without -w");
        host.print(&message);
        match host.choose(&message, Choice::Cancel) {
            Choice::Anyway => return true,
            Choice::Free if host.prune_emergency(repo) => (),
            _ => {
                host.print("Cancelled. No worktree was created.");
                return false;
            }
        }
        gap = worktree_space_shortfall(host, repo, revision);
        let after = gap
            .as_ref()
            .map(|v| v.free_bytes)
            .or_else(|| host.free_bytes(&existing_dir(repo)))
            .unwrap_or_default();
        host.print(&format!(
            "Freed {}. {} free now.",
            size(after.saturating_sub(s.free_bytes)),
            size(after)
        ));
    }
    true
}

pub fn anyway_flag(rest: &str) -> (bool, String) {
    let mut anyway = false;
    let mut kept = Vec::new();
    for token in rest.split_whitespace() {
        if token == "--anyway" {
            anyway = true;
        } else {
            kept.push(token);
        }
    }
    (anyway, kept.join(" "))
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    WorktreeSpaceShortfall {
        path,
        free_bytes,
        checkout_bytes,
        floor_bytes,
    }
}

pub const DEFAULT_MIN_FREE_GB: usize = 2;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_clone_counts_missing_blobs_without_network_access() {
        assert_eq!(checkout_bytes("0 blob a BAD\tfile\0"), 65536);
        assert_eq!(
            checkout_bytes(
                "0 blob a 3\tx\x000 blob b 6\ty\x000 blob c BAD\tz\x000 commit d -\tmod"
            ),
            13
        );
        assert_eq!(floor_bytes(&json!({"worktree_min_free_gb":"0.5"})), GB / 2);
        assert_eq!(floor_bytes(&json!({"worktree_min_free_gb":-1})), 0);
        assert_eq!(floor_bytes(&Value::Null), 2 * GB);
        assert_eq!(
            anyway_flag("--anyway new   a --anyway"),
            (true, "new a".to_owned())
        );
    }

    struct Host(u64, bool);
    impl SpaceHost for Host {
        fn config(&self) -> &Value {
            &Value::Null
        }
        fn free_bytes(&mut self, _: &Path) -> Option<u64> {
            Some(self.0)
        }
        fn local_git(&mut self, _: &Path, args: &[&str], _: Duration) -> Option<String> {
            assert!(self.0 >= 2 * GB);
            assert_eq!(args[0], "--no-lazy-fetch");
            Some("0 blob abc 1\tx".into())
        }
        fn main_thread_tty(&self) -> bool {
            self.1
        }
        fn print(&mut self, _: &str) {}
        fn choose(&mut self, _: &str, default: Choice) -> Choice {
            assert!(self.1 && default == Choice::Cancel);
            Choice::Free
        }
        fn prune_emergency(&mut self, _: &Path) -> bool {
            self.0 = 2 * GB + 2;
            true
        }
    }

    #[test]
    fn only_interactive_reclaim_may_retry_and_equality_passes() {
        let path = Path::new(".");
        let mut host = Host(1, false);
        assert!(!resolve_shortfall(&mut host, path, "HEAD", "", "cancel"));
        host.1 = true;
        assert!(resolve_shortfall(&mut host, path, "HEAD", "", "cancel"));
        assert_eq!(host.0, 2 * GB + 2);
    }
}
