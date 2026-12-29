//! Build an /init request for an explicitly selected workspace. No agent invocation.
use crate::gateway::session_terminal_cwd::TurnCwd;
use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub fn build_init_prompt(cwd: &str, existing: Option<&str>, extra: &str) -> String {
    let action = if existing.is_some() {
        "UPDATE the existing"
    } else {
        "generate an"
    };
    let target = Path::new(cwd).join("AGENTS.md");
    let mut prompt = format!(
        "[/init] The user wants you to {action} AGENTS.md project-instructions file for the project at {cwd}.\n\
        Explain the project, setup, build, test and lint commands, observed conventions and pitfalls for subsequent Amateras sessions.\n\
        1. Inspect the repository using read-only tools (read_file, search_files). Check manifests, lockfiles, Makefile, CI, layout, README, documentation and tests. Verify exact commands before including them.\n\
        2. Use write_file to write {}.\n\
        3. Confirm the path and summarize the coverage in one or two lines.\n",
        target.display()
    );
    if let Some(text) = existing {
        prompt.push_str("MERGE DISCIPLINE — preserve the author's intent, wording, rules and sections. Only fill omissions and make minimal corrections to demonstrably stale guidance. Do not regenerate the document from scratch.\n<<<EXISTING_AGENTS_MD\n");
        prompt.push_str(text);
        prompt.push_str("\nEXISTING_AGENTS_MD\n");
    }
    prompt.push_str("Keep the file under 100 lines where practical. Use a short title, one-paragraph overview and focused Markdown sections. Document exact invocations backed by repository evidence. Avoid invented commands, generic advice and unobserved conventions. Include concrete pitfalls only when discovered.");
    if !extra.trim().is_empty() {
        prompt.push_str("\n\nUSER NOTES — these override conflicting defaults above.\n");
        prompt.push_str(extra.trim());
    }
    prompt
}

pub fn resolve_session_cwd(
    explicit: Option<&Path>,
    sessions: &TurnCwd,
    session_key: Option<&str>,
    pinned: Option<&Path>,
) -> io::Result<PathBuf> {
    let ambient = std::env::var("AMATERAS_SESSION_KEY").unwrap_or_default();
    let key = session_key.unwrap_or(&ambient);
    let recorded = sessions.get_session_cwd(if key.is_empty() { "default" } else { key });
    let terminal = std::env::var_os("TERMINAL_CWD").map(PathBuf::from);
    for dir in [
        explicit,
        recorded.map(Path::new),
        pinned,
        terminal.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        if dir.is_dir() {
            return dir.canonicalize();
        }
    }
    std::env::current_dir()?.canonicalize()
}

pub fn build_init_prompt_for_cwd(
    cwd: Option<&Path>,
    extra: &str,
    session_key: Option<&str>,
    sessions: &TurnCwd,
    pinned: Option<&Path>,
) -> io::Result<String> {
    let resolved = resolve_session_cwd(cwd, sessions, session_key, pinned)?;
    let path = resolved.join("AGENTS.md");
    let existing = match path.symlink_metadata() {
        Ok(meta) if meta.is_file() && path.canonicalize()? == path => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if meta.nlink() != 1 {
                    return Err(io::Error::other("linked instructions refused"));
                }
            }
            let raw = fs::read(path)?;
            Some(
                String::from_utf8_lossy(raw.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&raw))
                    .into_owned(),
            )
        }
        Ok(_) => return Err(io::Error::other("expected a project-local AGENTS.md")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    let root = resolved
        .to_str()
        .ok_or_else(|| io::Error::other("project path must be UTF-8"))?;
    Ok(build_init_prompt(root, existing.as_deref(), extra))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn even_empty_files_get_update_discipline() {
        assert!(build_init_prompt("repo", Some(""), "").contains("MERGE DISCIPLINE"));
        assert!(!build_init_prompt("repo", None, "").contains("MERGE DISCIPLINE"));
        let merged = build_init_prompt("repo", Some("Rule"), "  preserve  ");
        assert!(merged.contains("\nRule\n"));
        assert!(merged.ends_with("\npreserve"));
    }

    #[test]
    fn stale_worktree_uses_recorded_session() {
        let temp = std::env::temp_dir().canonicalize().unwrap();
        let mut sessions = TurnCwd::default();
        sessions.record_session_cwd("id", temp.to_str().unwrap());
        assert_eq!(
            resolve_session_cwd(Some(Path::new("")), &sessions, Some("id"), None).unwrap(),
            temp
        );
    }
}
