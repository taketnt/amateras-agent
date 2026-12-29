//! Check local ancestry without fetching missing objects.
use std::path::Path;
use std::time::Duration;

pub struct Stamp<'a> {
    pub source: &'a str,
    pub commit: &'a str,
}

pub struct Probe<'a> {
    pub cwd: &'a Path,
    pub args: [&'a str; 4],
    pub env: [(&'static str, &'static str); 2],
    pub timeout: Duration,
}

pub fn checkout_contains(
    root: &Path,
    sha: &str,
    stamp: Option<Stamp<'_>>,
    run_git: impl FnOnce(Probe<'_>) -> std::io::Result<i32>,
) -> bool {
    if sha.is_empty() || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return false;
    }
    if let Some(stamp) = stamp {
        if !stamp.commit.is_empty() && (stamp.source != "git" || !root.join(".git").exists()) {
            return stamp.commit.starts_with(sha) || sha.starts_with(stamp.commit);
        }
    }
    let probe = Probe {
        cwd: root,
        args: ["merge-base", "--is-ancestor", sha, "HEAD"],
        env: [("GIT_TERMINAL_PROMPT", "0"), ("GIT_NO_LAZY_FETCH", "1")],
        timeout: Duration::from_secs(10),
    };
    matches!(run_git(probe), Ok(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stamp_avoids_git_and_missing_objects_remain_local() {
        let root = Path::new(".");
        let stamp = Stamp {
            source: "package",
            commit: "abcde",
        };
        assert!(checkout_contains(root, "abc", Some(stamp), |_| panic!()));
        assert!(!checkout_contains(root, "--help", None, |_| panic!()));
        assert!(checkout_contains(root, "abc", None, |probe| {
            assert_eq!(probe.env[1], ("GIT_NO_LAZY_FETCH", "1"));
            assert_eq!(probe.args[2], "abc");
            Ok(0)
        }));
    }
}
