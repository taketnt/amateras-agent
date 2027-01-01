//! Read-only local update preflight. This module does not fetch, push or change refs.
use super::update_cmd_stash::scan_local_changes;
use crate::utils::git::{run_git, CompletedProcess};
use serde_json::{json, Value};
use std::{collections::BTreeMap, path::Path, time::Duration};

pub fn is_object_id(id: &str) -> bool {
    matches!(id.len(), 40 | 64)
        && id.bytes().all(|b| b.is_ascii_hexdigit())
        && id.bytes().any(|b| b != b'0')
}

fn local_git(root: &Path, args: &[&str]) -> Result<CompletedProcess, String> {
    let git = if cfg!(windows) {
        r"C:\Program Files\Git\cmd\git.exe"
    } else {
        "/usr/bin/git"
    };
    let null = if cfg!(windows) { "NUL" } else { "/dev/null" };
    let env = BTreeMap::from([
        ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
        ("GIT_CONFIG_GLOBAL".into(), null.into()),
        ("GIT_OPTIONAL_LOCKS".into(), "0".into()),
        ("GIT_NO_LAZY_FETCH".into(), "1".into()),
        ("GIT_ALLOW_PROTOCOL".into(), "".into()),
        ("GIT_TERMINAL_PROMPT".into(), "0".into()),
        ("GIT_NO_REPLACE_OBJECTS".into(), "1".into()),
        ("LC_ALL".into(), "C".into()),
    ]);
    let mut argv = vec![
        "--no-pager",
        "--no-optional-locks",
        "-c",
        "core.fsmonitor=false",
        "-c",
        "core.untrackedCache=false",
        "-c",
        "maintenance.auto=false",
        "-c",
        "gc.auto=0",
        "-c",
        "protocol.allow=never",
        "-c",
        "submodule.recurse=false",
        "-c",
        "core.preloadIndex=false",
    ];
    argv.extend_from_slice(args);
    run_git(
        &argv,
        Some(root),
        Some(&env),
        Duration::from_secs(60),
        Some(git),
    )
    .map_err(|_| "could not inspect the local Git checkout".to_owned())
}

pub(super) fn stdout(root: &Path, args: &[&str]) -> Result<String, String> {
    let output = local_git(root, args)?;
    if !output.status.success() || output.stdout.contains('\u{fffd}') {
        return Err("unverifiable Git checkout".into());
    }
    Ok(output.stdout)
}

pub fn head_and_branch(root: &Path) -> Result<(String, String), String> {
    let head = stdout(root, &["rev-parse", "--verify", "HEAD^{commit}"])?;
    let branch = stdout(root, &["rev-parse", "--abbrev-ref", "HEAD"])?;
    let (head, branch) = (head.trim(), branch.trim());
    if !is_object_id(head) || branch.is_empty() || branch.chars().any(char::is_control) {
        return Err("invalid checkout identity".into());
    }
    Ok((head.into(), branch.into()))
}

pub fn branch_head_label(branch: &str, head: &str) -> Option<String> {
    if branch.is_empty() || !is_object_id(head) || branch.chars().any(char::is_control) {
        return None;
    }
    let name = if branch == "HEAD" { "detached" } else { branch };
    Some(format!("{name} @ {}", &head[..7]))
}

/// Inspect a trusted local checkout root only. Refuse filter drivers before invoking status.
/// Avoid exposing filenames, remote URLs or Git diagnostics in the returned object.
pub fn inspect_checkout(root: &Path) -> Result<Value, String> {
    let root = root.canonicalize().map_err(|_| "missing checkout")?;
    if !root.is_dir()
        || !root
            .join(".git")
            .try_exists()
            .map_err(|_| "inaccessible Git metadata")?
    {
        return Err("not a checkout root".into());
    }
    let top = stdout(&root, &["rev-parse", "--show-toplevel"])?;
    if Path::new(top.trim_end_matches('\n'))
        .canonicalize()
        .ok()
        .as_ref()
        != Some(&root)
    {
        return Err("checkout root mismatch".into());
    }
    if root
        .join(".gitmodules")
        .try_exists()
        .map_err(|_| "inaccessible submodule configuration")?
    {
        return Err("checkout requires submodule inspection".into());
    }
    let filters = local_git(
        &root,
        &[
            "config",
            "--includes",
            "--name-only",
            "--get-regexp",
            r"^(filter\..*\.(clean|process)|extensions\.partialclone|remote\..*\.promisor)$",
        ],
    )?;
    if filters.status.code() != Some(1) {
        return Err("checkout needs a host-verified filter or partial-clone inspection".into());
    }
    let (head, branch) = head_and_branch(&root)?;
    let status = stdout(
        &root,
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=normal",
            "--ignore-submodules=dirty",
        ],
    )?;
    let changes = scan_local_changes(&status, None).map_err(str::to_owned)?;
    let git_dir = stdout(&root, &["rev-parse", "--absolute-git-dir"])?;
    let git_dir = Path::new(git_dir.trim_end_matches('\n'));
    let mut in_progress = false;
    for name in [
        "MERGE_HEAD",
        "REVERT_HEAD",
        "CHERRY_PICK_HEAD",
        "rebase-merge",
        "rebase-apply",
        "BISECT_LOG",
        "sequencer",
        "HEAD.lock",
        "index.lock",
        "shallow.lock",
        "packed-refs.lock",
    ] {
        in_progress |= git_dir
            .join(name)
            .try_exists()
            .map_err(|_| "unreadable checkout state")?;
    }
    if head_and_branch(&root)? != (head.clone(), branch.clone()) {
        return Err("checkout changed during inspection".into());
    }
    let dirty = changes.tracked || !changes.stash_untracked.is_empty();
    Ok(
        json!({"head":head,"branch":branch,"detached":branch=="HEAD",
        "dirty":dirty,"tracked":changes.tracked,"untracked":changes.stash_untracked.len(),
        "conflicted":changes.conflicted,"in_progress":in_progress,"clean":!dirty && !in_progress}),
    )
}

pub fn assess_parked_branch_switch(
    enabled: bool,
    status: &Value,
    ahead: Option<usize>,
    promisor: bool,
    cherry: Option<&str>,
) -> (bool, String) {
    if !enabled {
        return (false, "disabled".into());
    }
    if status["dirty"] == true {
        return (false, "dirty".into());
    }
    if status["clean"] != true || ahead.is_none() {
        return (false, "unverifiable".into());
    }
    let mut count = ahead.unwrap_or_default();
    if !promisor && count > 0 {
        if let Some(lines) = cherry {
            count = lines.lines().filter(|s| s.starts_with('+')).count();
        }
    }
    (
        true,
        if count == 0 {
            String::new()
        } else {
            format!("unmerged:{count}")
        },
    )
}

pub fn merge_config_safe(branch: &str, options: &[String], twohead: &[String]) -> bool {
    !branch.is_empty()
        && !branch.chars().any(char::is_control)
        && options
            .iter()
            .all(|v| matches!(v.trim(), "" | "--ff" | "--ff-only" | "--no-ff"))
        && twohead.iter().all(|v| v.trim().is_empty())
}

pub fn is_amateras_origin(url: &str) -> bool {
    let url = url.trim().trim_end_matches('/');
    let name = url.strip_suffix(".git").unwrap_or(url);
    [
        "https://github.com/",
        "ssh://git@github.com/",
        "git@github.com:",
    ]
    .iter()
    .any(|prefix| {
        name.strip_prefix(*prefix)
            .is_some_and(|repo| repo.eq_ignore_ascii_case("taketnt/amateras-agent"))
    })
}

crate::hermes_cli::config::readers! {
    UpdateCfg {
        auto_switch_parked_branch => true,
    }
}

pub fn lookup_parked_skip_why(key: &str) -> Option<&'static str> {
    match key {
        "dirty" => Some("the working tree has uncommitted changes"),
        "disabled" => Some("updates.auto_switch_parked_branch is set to false in config.yaml"),
        _ => None,
    }
}

pub const ORPHAN_RESCUE_REF_MAX_AGE_DAYS: usize = 30;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origin_must_be_the_public_project() {
        assert!(is_amateras_origin(
            "git@github.com:taketnt/amateras-agent.git"
        ));
        assert!(!is_amateras_origin(
            "https://github.com/taketnt/amateras-agent-fork"
        ));
        assert!(!is_amateras_origin(
            "https://other.invalid/taketnt/amateras-agent"
        ));
    }

    #[test]
    fn checked_switch_assessment() {
        let clean = json!({"clean":true,"dirty":false});
        assert_eq!(
            assess_parked_branch_switch(true, &clean, Some(3), false, Some("- a\n+ b")),
            (true, "unmerged:1".into())
        );
        assert!(!assess_parked_branch_switch(true, &Value::Null, Some(0), false, None).0);
        assert!(!merge_config_safe("main", &["--squash".into()], &[]));
    }
}
