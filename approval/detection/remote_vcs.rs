//! Detect remote writes with argument-aware option handling.
use super::wrappers::{segments, Incomplete};
use std::collections::BTreeSet;
pub const GH_PR_MERGE_DESCRIPTION: &str = "Pull request merge";
pub const GH_API_WRITE_DESCRIPTION: &str = "Repository API write";
pub const GH_RELEASE_DESCRIPTION: &str = "Release creation or deletion";
pub const GH_RELEASE_EDIT_DESCRIPTION: &str = "Published release edit";
pub const GIT_PUSH_DEFAULT_BRANCH_DESCRIPTION: &str = "Push targeting a default branch";
pub const GIT_PUSH_ALL_DESCRIPTION: &str = "Push including all branches";
pub const INCOMPLETE: &str = "Remote write target could not be verified";
fn github_api(args: &[String]) -> Result<bool, Incomplete> {
    let mut method = None;
    let mut data = false;
    let mut graphql = false;
    let mut mutation = false;
    let mut i = 0;
    while let Some(arg) = args.get(i) {
        let raw = arg.as_str();
        let lower = raw.to_ascii_lowercase();
        graphql |= lower.trim_matches('/') == "graphql";
        mutation |= lower
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .any(|w| w == "mutation");
        let value = if matches!(raw, "-X" | "--method") {
            i += 1;
            Some(args.get(i).ok_or(Incomplete)?.as_str())
        } else {
            raw.strip_prefix("--method=")
                .or_else(|| raw.strip_prefix("-X").map(|s| s.trim_start_matches('=')))
        };
        if let Some(v) = value {
            if method.is_some() {
                return Err(Incomplete);
            }
            method = Some(v.to_ascii_lowercase());
        }
        if raw.starts_with("-f")
            || raw.starts_with("-F")
            || matches!(
                raw.split('=').next(),
                Some("--field" | "--raw-field" | "--input")
            )
        {
            data = true
        }
        if raw.starts_with("--input") && args.iter().any(|v| v.trim_matches('/') == "graphql") {
            return Err(Incomplete);
        }
        i += 1;
    }
    if graphql && mutation {
        return Ok(true);
    }
    match method.as_deref() {
        Some("get" | "head") => Ok(false),
        Some("post" | "patch" | "put" | "delete") => Ok(true),
        Some(_) => Err(Incomplete),
        None => Ok(data && !graphql),
    }
}
fn gh(args: &[String]) -> Result<Option<&'static str>, Incomplete> {
    let mut i = 0;
    while let Some(w) = args.get(i) {
        if matches!(w.as_str(), "-R" | "--repo") {
            i += 2;
        } else if w.starts_with("--repo=") || w.starts_with("-R") {
            i += 1;
        } else {
            break;
        }
    }
    let Some(cmd) = args.get(i) else {
        return Ok(None);
    };
    let rest = &args[i + 1..];
    let has = |word: &str| rest.iter().any(|s| s.eq_ignore_ascii_case(word));
    match cmd.to_ascii_lowercase().as_str() {
        "pr" if has("merge") => Ok(Some(GH_PR_MERGE_DESCRIPTION)),
        "release" if has("create") || has("delete") => Ok(Some(GH_RELEASE_DESCRIPTION)),
        "release" if has("edit") => Ok(Some(GH_RELEASE_EDIT_DESCRIPTION)),
        "api" if github_api(rest)? => Ok(Some(GH_API_WRITE_DESCRIPTION)),
        _ if cmd.starts_with('-')
            && rest
                .iter()
                .any(|s| matches!(s.as_str(), "api" | "pr" | "release")) =>
        {
            Err(Incomplete)
        }
        _ => Ok(None),
    }
}
fn git(args: &[String]) -> Result<Option<&'static str>, Incomplete> {
    let mut i = 0;
    while let Some(w) = args.get(i) {
        if !w.starts_with('-') {
            break;
        }
        if matches!(
            w.as_str(),
            "-c" | "-C"
                | "--git-dir"
                | "--work-tree"
                | "--namespace"
                | "--exec-path"
                | "--super-prefix"
                | "--config-env"
                | "--attr-source"
        ) {
            i += 1;
        }
        i += 1;
    }
    if !args.get(i).is_some_and(|w| w.eq_ignore_ascii_case("push")) {
        return Ok(None);
    }
    i += 1;
    let (mut options, mut repo, mut all, mut dry, mut default_branch, mut refs) =
        (true, false, false, false, false, 0);
    while let Some(w) = args.get(i) {
        if options && w == "--" {
            options = false;
        } else if options && w.starts_with('-') {
            match w.as_str() {
                "--dry-run" | "-n" => dry = true,
                "--no-dry-run" => dry = false,
                "--all" | "--mirror" | "--branches" => all = true,
                "-o" | "--push-option" | "--repo" | "--receive-pack" | "--exec" => {
                    repo |= w == "--repo";
                    i += 1;
                    if i >= args.len() {
                        return Err(Incomplete);
                    }
                }
                _ if w.starts_with("--repo=") => repo = true,
                _ => {}
            }
        } else if !repo {
            repo = true;
        } else {
            refs += 1;
            let dest = w.trim_start_matches('+').rsplit(':').next().unwrap_or("");
            let dest = dest.strip_prefix("refs/heads/").unwrap_or(dest);
            if dest.is_empty()
                || dest.contains(['*', '?', '['])
                || dest.eq_ignore_ascii_case("HEAD")
            {
                return Err(Incomplete);
            }
            default_branch |=
                dest.eq_ignore_ascii_case("main") || dest.eq_ignore_ascii_case("master");
        }
        i += 1;
    }
    if dry {
        return Ok(None);
    }
    if all {
        return Ok(Some(GIT_PUSH_ALL_DESCRIPTION));
    }
    if default_branch {
        return Ok(Some(GIT_PUSH_DEFAULT_BRANCH_DESCRIPTION));
    }
    if refs == 0 {
        return Err(Incomplete);
    }
    Ok(None)
}
pub fn detect_remote_writes(command: &str) -> Vec<&'static str> {
    let mut found = BTreeSet::new();
    let Ok(parts) = segments(command) else {
        return vec![INCOMPLETE];
    };
    for s in parts {
        let r = match s.program().as_str() {
            "gh" => gh(s.args()),
            "git" => git(s.args()),
            "git-push" => Err(Incomplete),
            _ => continue,
        };
        match r {
            Ok(Some(desc)) => {
                found.insert(desc);
            }
            Err(_) => {
                found.insert(INCOMPLETE);
            }
            _ => {}
        }
    }
    found.into_iter().collect()
}
pub fn requires_review(command: &str) -> bool {
    !detect_remote_writes(command).is_empty()
}
