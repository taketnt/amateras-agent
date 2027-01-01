//! Shared CLI and gateway workspace diff collection.
use crate::utils::git::run_git;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io;
use std::path::{Component, Path};
use std::time::Duration;

pub const VALID_MODES: &[&str] = &["working", "staged", "all"];
const LIMIT: usize = 50;
const REFUSED: &str =
    "git could not be run safely for this repository (git filter discovery failed).";

pub enum WorkspaceGit {
    Missing,
    Refused,
    /// Absolute executable with noninteractive environment. The authorizing host must
    /// disable repository filter commands, hooks, fsmonitor, pagers and credentials.
    Approved {
        executable: String,
        env: BTreeMap<String, String>,
    },
}

fn failure(error: &str) -> Value {
    json!({"success":false, "error":error})
}

pub fn collect_working_diff(
    cwd: &Path,
    mode: &str,
    paths: &[&str],
    mut authorize: impl FnMut(&Path, &[&str]) -> WorkspaceGit,
) -> Value {
    collect(mode, paths, |args, timeout| {
        let (git, mut env) = match authorize(cwd, args) {
            WorkspaceGit::Missing => return Ok((127, String::new())),
            WorkspaceGit::Approved { executable, env } if Path::new(&executable).is_absolute() => {
                (executable, env)
            }
            _ => return Ok((-1, String::new())),
        };
        env.insert("GIT_TERMINAL_PROMPT".into(), "0".into());
        env.insert("GIT_ALLOW_PROTOCOL".into(), String::new());
        env.insert("GIT_NO_LAZY_FETCH".into(), "1".into());
        let mut argv = vec!["-c", "core.quotePath=false", "-c", "core.fsmonitor=false"];
        argv.extend_from_slice(args);
        let result = run_git(
            &argv,
            Some(cwd),
            Some(&env),
            Duration::from_secs(timeout),
            Some(&git),
        )?;
        Ok((result.status.code().unwrap_or(128), result.stdout))
    })
}

fn collect(
    mode: &str,
    paths: &[&str],
    mut run: impl FnMut(&[&str], u64) -> io::Result<(i32, String)>,
) -> Value {
    if !VALID_MODES.contains(&mode) {
        return failure(&format!(
            "Unknown mode '{mode}'. Use: {}",
            VALID_MODES.join(", ")
        ));
    }
    match run(&["rev-parse", "--is-inside-work-tree"], 5) {
        Ok((0, _)) => {}
        Ok((127, _)) => return failure("git is not installed or not on PATH."),
        Ok((-1, _)) => return failure(REFUSED),
        Ok(_) => return failure("Not a git repository."),
        Err(e) => return failure(&format!("git failed: {e}")),
    }
    let mut base = vec!["diff", "--no-ext-diff", "--no-textconv"];
    match mode {
        "all" => base.push("HEAD"),
        "staged" => base.push("--cached"),
        _ => {}
    }
    let mut parts = Vec::new();
    for stat in [true, false] {
        let mut args = base.clone();
        if stat {
            args.push("--stat");
        }
        if !paths.is_empty() {
            args.push("--");
            args.extend_from_slice(paths);
        }
        match run(&args, if stat { 15 } else { 30 }) {
            Ok((-1, _)) => return failure(REFUSED),
            Ok((_, text)) => parts.push(text.trim().to_owned()),
            Err(e) if e.kind() == io::ErrorKind::TimedOut => return failure("git diff timed out."),
            Err(e) => return failure(&format!("git failed: {e}")),
        }
    }
    let stat = &parts[0];
    let mut diff = parts[1].clone();
    let mut untracked: Vec<String> = Vec::new();
    if mode != "staged" && paths.is_empty() {
        match run(&["ls-files", "--others", "--exclude-standard", "-z"], 15) {
            Ok((0, out)) => {
                untracked = out
                    .split('\0')
                    .filter(|s| !s.trim().is_empty())
                    .map(str::to_owned)
                    .collect();
            }
            Ok((-1, _)) => return failure(REFUSED),
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::TimedOut => return failure("git diff timed out."),
            Err(e) => return failure(&format!("git failed: {e}")),
        }
        let null = if cfg!(windows) { "NUL" } else { "/dev/null" };
        for rel in untracked.iter().take(LIMIT) {
            if !Path::new(rel)
                .components()
                .all(|c| matches!(c, Component::Normal(_)))
            {
                return failure(REFUSED);
            }
            let args = [
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "--no-index",
                "--",
                null,
                rel.as_str(),
            ];
            match run(&args, 15) {
                Ok((-1, _)) => return failure(REFUSED),
                Ok((_, out)) if !out.trim().is_empty() => {
                    diff.push('\n');
                    diff.push_str(out.trim_end_matches('\n'));
                }
                _ => {}
            }
        }
        if untracked.len() > LIMIT {
            diff.push_str(&format!(
                "\n... ({} more untracked files not shown)",
                untracked.len() - LIMIT
            ));
        }
    }
    let diff = diff.trim();
    let mut result = json!({"success":true, "stat":stat, "diff":diff, "untracked":untracked});
    if stat.is_empty() && diff.is_empty() && untracked.is_empty() {
        result["empty"] = Value::Bool(true);
    }
    result
}

pub const GIT_TIMEOUT: usize = 15;
pub const MAX_UNTRACKED_FILES: usize = 50;

crate::native::inputs::assign! {
    Result {
        set_empty ["empty"] => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_before_launch_and_keeps_literal_path() {
        let missing =
            collect_working_diff(Path::new("."), "working", &[], |_, _| WorkspaceGit::Refused);
        assert_eq!(missing["error"], REFUSED);
        let result = collect("staged", &["--a b"], |args, _| {
            if args[0] != "rev-parse" {
                assert!(args.contains(&"--cached"));
                assert!(args.ends_with(&["--", "--a b"]));
            }
            Ok((0, String::new()))
        });
        assert_eq!(result["empty"], true);
    }

    #[test]
    fn untracked_cap_and_exit_one() {
        let mut count = 0;
        let result = collect("all", &[], |args, _| {
            if args[0] == "ls-files" {
                return Ok((0, "a b\0".repeat(51)));
            }
            if args.contains(&"--no-index") {
                count += 1;
                return Ok((1, "+data\n".into()));
            }
            Ok((0, String::new()))
        });
        assert_eq!(count, 50);
        assert!(result["diff"].as_str().unwrap().starts_with("+data\n"));
        assert!(result["diff"]
            .as_str()
            .unwrap()
            .ends_with("(1 more untracked files not shown)"));
    }
}
