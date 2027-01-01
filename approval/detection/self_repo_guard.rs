//! Static protection for the running checkout. Never invoke Git or a shell to resolve aliases.
use super::{
    deny_projection::{basename, executable, payload, scan, Checked, UNKNOWN},
    git_options::{git_subcommand, GIT_GLOBAL_OPTIONS_WITH_VALUE},
};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

const BUILTINS: &[&str] = &[
    "add",
    "am",
    "apply",
    "blame",
    "branch",
    "bundle",
    "cat-file",
    "clean",
    "clone",
    "commit",
    "config",
    "describe",
    "diff",
    "fetch",
    "format-patch",
    "grep",
    "help",
    "init",
    "log",
    "ls-files",
    "ls-remote",
    "ls-tree",
    "maintenance",
    "merge-base",
    "mv",
    "notes",
    "push",
    "range-diff",
    "reflog",
    "remote",
    "repack",
    "replace",
    "reset",
    "restore",
    "rev-list",
    "rev-parse",
    "rm",
    "shortlog",
    "show",
    "show-ref",
    "stash",
    "status",
    "submodule",
    "tag",
    "worktree",
];
pub fn guard_active() -> bool {
    cfg!(windows)
}
pub fn get_running_source_root() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    exe.ancestors()
        .skip(1)
        .find(|p| p.join(".git").exists())
        .map(Path::to_path_buf)
}
fn resolve(path: &str, cwd: &Path) -> Checked<PathBuf> {
    if path.contains(['$', '%', '*', '?', '[']) || path == "-" {
        return Err(UNKNOWN);
    }
    let p = if path == "~" || path.starts_with("~/") {
        let h = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .ok_or(UNKNOWN)?;
        PathBuf::from(h).join(path.strip_prefix("~/").unwrap_or(""))
    } else {
        cwd.join(path)
    };
    let mut resolved = PathBuf::new();
    for component in p.components() {
        match component {
            std::path::Component::ParentDir => {
                resolved.pop();
            }
            std::path::Component::CurDir => {}
            _ => {
                resolved.push(component);
                match resolved.canonicalize() {
                    Ok(p) => resolved = p,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(_) => return Err(UNKNOWN),
                }
            }
        }
    }
    Ok(resolved)
}
fn within(p: &Path, root: &Path) -> bool {
    if cfg!(windows) {
        Path::new(&p.to_string_lossy().to_lowercase())
            .starts_with(root.to_string_lossy().to_lowercase())
    } else {
        p.starts_with(root)
    }
}
pub fn mutates_worktree(sub: &str, args: &[String]) -> bool {
    let flags = || args.iter().take_while(|s| s.as_str() != "--");
    let flag = |long: &str, letter: char| {
        flags().any(|s| {
            s == long || (s.starts_with('-') && !s.starts_with("--") && s.contains(letter))
        })
    };
    match sub {
        "reset" => flags().any(|a| {
            matches!(
                a.as_str(),
                "--hard" | "--merge" | "--keep" | "--h" | "--ha" | "--har"
            )
        }),
        "stash" => !matches!(
            args.iter()
                .find(|s| !s.starts_with('-'))
                .map(String::as_str),
            Some("list" | "show" | "create" | "store" | "drop" | "clear")
        ),
        "clean" => !flag("--dry-run", 'n'),
        "restore" => flag("--worktree", 'W') || !flag("--staged", 'S'),
        "checkout" | "switch" | "rebase" | "merge" | "pull" | "cherry-pick" | "revert"
        | "bisect" => true,
        _ => false,
    }
}
fn inspect_git(
    args: &[String],
    cwd: &Path,
    root: &Path,
    env_tree: Option<&str>,
    depth: usize,
) -> Checked<Option<String>> {
    if depth > 4 {
        return Err(UNKNOWN);
    }
    let Some(pos) = git_subcommand(args)? else {
        return Ok(None);
    };
    let mut target = cwd.to_path_buf();
    let mut tree = env_tree.map(str::to_string);
    let mut aliases = BTreeMap::new();
    let mut i = 0;
    while i < pos {
        let a = args[i].as_str();
        i += 1;
        let (key, value) = if GIT_GLOBAL_OPTIONS_WITH_VALUE.contains(&a) {
            i += 1;
            (a, args.get(i - 1).ok_or(UNKNOWN)?.as_str())
        } else if let Some(v) = a.strip_prefix("-C") {
            ("-C", v)
        } else if let Some(v) = a.strip_prefix("-c") {
            ("-c", v)
        } else if let Some(pair) = a.split_once('=') {
            pair
        } else {
            continue;
        };
        match key {
            "-C" => target = resolve(value, &target)?,
            "--work-tree" => tree = Some(value.into()),
            "--git-dir" | "--config-env" | "--exec-path" => return Err(UNKNOWN),
            "-c" => {
                let (k, v) = value.split_once('=').ok_or(UNKNOWN)?;
                let k = k.to_ascii_lowercase();
                if let Some(alias) = k.strip_prefix("alias.") {
                    aliases.insert(alias.to_string(), v);
                }
                if k == "core.worktree" {
                    tree = Some(v.into());
                }
            }
            _ => {}
        }
    }
    if let Some(path) = tree {
        target = resolve(&path, &target)?
    }
    let sub = args[pos].to_ascii_lowercase();
    let tail = &args[pos + 1..];
    if sub == "worktree" {
        let mut operands = tail.iter().filter(|s| !s.starts_with('-'));
        if let Some(action @ ("move" | "remove")) = operands.next().map(String::as_str) {
            let victim = resolve(operands.next().ok_or(UNKNOWN)?, &target)?;
            if within(&victim, root) && within(root, &victim) {
                return Ok(Some(format!("git worktree {action}")));
            }
        }
        return Ok(None);
    }
    if mutates_worktree(&sub, tail) {
        return Ok(within(&target, root).then(|| format!("git {sub}")));
    }
    if BUILTINS.contains(&sub.as_str()) {
        return Ok(None);
    }
    let alias = aliases.get(&sub).ok_or(UNKNOWN)?;
    if let Some(script) = alias.strip_prefix('!') {
        return inspect(script, &target, root, depth + 1);
    }
    let parsed = scan(alias)?;
    if parsed.len() != 1 {
        return Err(UNKNOWN);
    }
    let mut expanded: Vec<_> = parsed[0].iter().map(|w| w.text.clone()).collect();
    expanded.extend_from_slice(tail);
    inspect_git(&expanded, &target, root, None, depth + 1)
}
fn inspect(command: &str, cwd: &Path, root: &Path, depth: usize) -> Checked<Option<String>> {
    if depth > 4 {
        return Err(UNKNOWN);
    }
    let mut dir = cwd.to_path_buf();
    let mut end = 0;
    let mut cd = false;
    for words in scan(command)? {
        if cd
            && !matches!(
                command[end..words[0].start].trim_matches([' ', '\t']),
                "&&" | ";" | "\n"
            )
        {
            return Err(UNKNOWN);
        }
        end = words.last().ok_or(UNKNOWN)?.end;
        cd = false;
        let Some(pos) = executable(&words)? else {
            if words.iter().any(|w| w.text.starts_with("GIT_")) {
                return Err(UNKNOWN);
            }
            continue;
        };
        let tool = basename(&words[pos].text).to_ascii_lowercase();
        let args: Vec<_> = words[pos + 1..].iter().map(|w| w.text.clone()).collect();
        let mut env_tree = None;
        for w in &words[..pos] {
            if let Some(path) = w.text.strip_prefix("GIT_WORK_TREE=") {
                env_tree = Some(path)
            } else if w.text.starts_with("GIT_") || matches!(w.text.as_str(), "-C" | "--chdir") {
                return Err(UNKNOWN);
            }
        }
        let found = match tool.as_str() {
            "cd" | "pushd" => {
                let path = args.iter().find(|s| !s.starts_with('-')).ok_or(UNKNOWN)?;
                dir = resolve(path, &dir)?;
                cd = true;
                None
            }
            "popd" | "alias" | "source" | "." => return Err(UNKNOWN),
            "git" => inspect_git(&args, &dir, root, env_tree, depth)?,
            "gh" | "hub" if within(&dir, root) => {
                let mut i = 0;
                while let Some(a) = args.get(i).filter(|s| s.starts_with('-')) {
                    i += if matches!(a.as_str(), "-R" | "--repo" | "--hostname") {
                        2
                    } else {
                        1
                    };
                }
                (args.get(i).map(String::as_str) == Some("pr")
                    && args.get(i + 1).map(String::as_str) == Some("checkout"))
                .then(|| format!("{tool} pr checkout"))
            }
            _ => {
                if let Some(inner) = payload(&tool, &args)? {
                    inspect(&inner, &dir, root, depth + 1)?
                } else {
                    None
                }
            }
        };
        if found.is_some() {
            return Ok(found);
        }
    }
    Ok(None)
}
pub fn detect_self_repo_git_mutation(
    command: &str,
    cwd: &Path,
    source_root: &Path,
) -> Checked<Option<String>> {
    let base = std::env::current_dir().map_err(|_| UNKNOWN)?;
    let root = resolve(source_root.to_str().ok_or(UNKNOWN)?, &base)?;
    let cwd = resolve(cwd.to_str().ok_or(UNKNOWN)?, &base)?;
    Ok(inspect(command, &cwd, &root, 0)?.map(|op| {
        format!(
            "{op} would modify the running Amateras checkout ({})",
            root.display()
        )
    }))
}
pub fn requires_review(command: &str) -> bool {
    if command.is_empty() {
        return false;
    }
    let Ok(cwd) = std::env::current_dir() else {
        return true;
    };
    let root = get_running_source_root().unwrap_or_else(|| cwd.clone());
    !matches!(
        detect_self_repo_git_mutation(command, &cwd, &root),
        Ok(None)
    )
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct Heredoc {
        delimiter: String,
        strip_tabs: bool,
        opener: i64,
        body: Vec<String> => [],
    }
}

pub const ORDERED_SHELL_EXECUTABLES: &[&str] = &["bash", "dash", "ksh", "sh", "zsh"];

pub const MAX_RECURSION: usize = 4;
