//! Read-only loss checks for worktree removal. A failed inspection always blocks removal.
use serde_json::Value;
use std::{
    fs, io,
    path::{Component, Path},
    time::Duration,
};

const OPAQUE: &[&str] = &[
    "node_modules",
    ".venv",
    "venv",
    "__pycache__",
    ".pytest_cache",
    ".mypy_cache",
    ".ruff_cache",
    ".tox",
    ".next",
    ".turbo",
    ".cache",
    ".gradle",
];
const MAX_ENTRIES: usize = 200_000;
pub const KEEP_UNARCHIVABLE: &str = "keep-unarchivable";
pub const KEEP_WORKTREE_REFS: &str = "keep-worktree-refs";
pub const KEEP_LARGE_UNTRACKED: &str = "keep-large-untracked";
pub const KEEP_SUBMODULE_WORK: &str = "keep-submodule-work";

/// Use the guarded local Git executable with optional locks and lazy fetching disabled.
/// Do not run unapproved external filters. Fail if the output cannot be decoded reliably.
pub trait RetentionHost {
    fn git(&self, wt: &Path, args: &[&str], stdin: &[u8], timeout: Duration) -> io::Result<String>;
    fn submodule_work(&self, wt: &Path, gitlinks: bool) -> io::Result<Option<String>>;
}

fn git(host: &impl RetentionHost, wt: &Path, args: &[&str]) -> io::Result<String> {
    host.git(wt, args, &[], Duration::from_secs(120))
}

#[derive(Default, Debug)]
pub struct Scan {
    pub embedded: Vec<String>,
    pub entries: usize,
    pub blind: String,
}

fn link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    meta.is_symlink()
}

fn safe_relative(wt: &Path, rel: &str, include_leaf: bool) -> io::Result<bool> {
    let mut path = wt.to_owned();
    let mut parts = Path::new(rel).components().peekable();
    if parts.peek().is_none() {
        return Err(io::Error::other("empty worktree path"));
    }
    while let Some(component) = parts.next() {
        let Component::Normal(name) = component else {
            return Err(io::Error::other("path outside worktree"));
        };
        path.push(name);
        if include_leaf || parts.peek().is_some() {
            match fs::symlink_metadata(&path) {
                Ok(info) if link(&info) => return Ok(false),
                Ok(_) => (),
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                Err(e) => return Err(e),
            }
        }
    }
    Ok(true)
}

fn walk(wt: &Path, rel: &str) -> Scan {
    let mut scan = Scan::default();
    let mut stack = vec![rel.to_owned()];
    let result = (|| -> io::Result<()> {
        while let Some(dir) = stack.pop() {
            for entry in fs::read_dir(wt.join(&dir))? {
                let entry = entry?;
                scan.entries += 1;
                if scan.entries > MAX_ENTRIES {
                    return Err(io::Error::other(
                        "over 200000 entries, embedded repository possible",
                    ));
                }
                if entry.file_name() == ".git" {
                    scan.embedded.push(dir.clone());
                    continue;
                }
                let meta = fs::symlink_metadata(entry.path())?;
                if meta.is_dir() && !link(&meta) {
                    let name = entry
                        .file_name()
                        .into_string()
                        .map_err(|_| io::Error::other("non-UTF8 directory"))?;
                    stack.push(format!("{dir}/{name}"));
                }
            }
        }
        Ok(())
    })();
    if let Err(error) = result {
        scan.blind = format!("could not inspect {rel}: {error}");
    }
    scan
}

fn ignored(host: &impl RetentionHost, wt: &Path) -> io::Result<Vec<String>> {
    let args = [
        "ls-files",
        "--others",
        "--ignored",
        "--exclude-standard",
        "--directory",
        "--no-empty-directory",
        "-z",
    ];
    match git(host, wt, &args) {
        Ok(s) => Ok(s
            .split('\0')
            .filter(|p| !p.is_empty())
            .map(str::to_owned)
            .collect()),
        Err(_) => {
            let args = [
                "status",
                "--porcelain",
                "-z",
                "--ignored=traditional",
                "--untracked-files=normal",
                "--no-renames",
            ];
            let out = git(host, wt, &args)?;
            Ok(out
                .split('\0')
                .filter_map(|s| s.strip_prefix("!! "))
                .map(str::to_owned)
                .collect())
        }
    }
}

fn named(paths: &[String]) -> String {
    let mut out = paths[..paths.len().min(5)].join(", ");
    if paths.len() > 5 {
        out.push_str(&format!(" (+{} more)", paths.len() - 5));
    }
    out
}

pub fn disposable_dirs(host: &impl RetentionHost, wt: &Path) -> io::Result<Vec<(String, String)>> {
    let mut found = Vec::new();
    for entry in ignored(host, wt)? {
        let Some(rel) = entry.strip_suffix('/') else {
            continue;
        };
        let leaf = rel.rsplit('/').next().unwrap_or_default();
        if !OPAQUE.contains(&leaf) || !safe_relative(wt, rel, true)? {
            continue;
        }
        let scan = walk(wt, rel);
        let why = if scan.embedded.is_empty() {
            scan.blind
        } else {
            format!("embedded repository {}", named(&scan.embedded))
        };
        found.push((rel.to_owned(), why));
    }
    Ok(found)
}

pub fn scan_tree(host: &impl RetentionHost, wt: &Path) -> io::Result<Scan> {
    let mut scan = Scan::default();
    let out = git(
        host,
        wt,
        &["ls-files", "--others", "--exclude-standard", "-z"],
    )?;
    for path in out.split('\0').filter_map(|p| p.strip_suffix('/')) {
        scan.embedded.push(path.to_owned());
    }
    for entry in ignored(host, wt)? {
        let Some(rel) = entry.strip_suffix('/') else {
            continue;
        };
        if !safe_relative(wt, rel, true)? {
            continue;
        }
        let sub = walk(wt, rel);
        scan.embedded.extend(sub.embedded);
        scan.entries += sub.entries;
        if !sub.blind.is_empty() {
            scan.blind = sub.blind;
            break;
        }
    }
    Ok(scan)
}

pub fn hidden_index_edits(host: &impl RetentionHost, wt: &Path) -> io::Result<Vec<String>> {
    let mut edits = Vec::new();
    let mut present = Vec::new();
    let out = git(host, wt, &["ls-files", "-v", "-s", "-z"])?;
    for record in out.split('\0').filter(|record| !record.is_empty()) {
        let (meta, rel) = record
            .split_once('\t')
            .ok_or_else(|| io::Error::other("bad index entry"))?;
        let fields: Vec<_> = meta.split_whitespace().collect();
        let [flag, mode, id, _] = fields.as_slice() else {
            return Err(io::Error::other("bad index flags"));
        };
        if *flag != "S" && !flag.chars().all(|c| c.is_ascii_lowercase()) {
            continue;
        }
        if !safe_relative(wt, rel, false)? {
            edits.push(rel.to_owned());
            continue;
        }
        match fs::symlink_metadata(wt.join(rel)) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                if *flag != "S" {
                    edits.push(rel.to_owned());
                }
            }
            Err(e) => return Err(e),
            Ok(info) => present.push((rel, *mode, *id, info)),
        }
    }
    for (rel, mode, id, info) in present {
        let path = wt.join(rel);
        let data = if mode == "120000" && info.is_symlink() {
            fs::read_link(path)?.as_os_str().as_encoded_bytes().to_vec()
        } else if mode != "120000" && info.is_file() && !link(&info) {
            fs::read(path)?
        } else {
            edits.push(rel.to_owned());
            continue;
        };
        let hash = |arg: &str| {
            host.git(
                wt,
                &["hash-object", "--stdin", arg],
                &data,
                Duration::from_secs(60),
            )
        };
        if hash("--no-filters")?.trim() != id && hash(&format!("--path={rel}"))?.trim() != id {
            edits.push(rel.to_owned());
        }
    }
    Ok(edits)
}

pub fn private_worktree_refs(host: &impl RetentionHost, wt: &Path) -> io::Result<Vec<String>> {
    let out = git(
        host,
        wt,
        &[
            "for-each-ref",
            "--format=%(refname)%00%(objectname)",
            "refs/worktree/",
            "refs/bisect/",
            "refs/rewritten/",
        ],
    )?;
    let mut private = Vec::new();
    for line in out.lines() {
        let (name, id) = line
            .split_once('\0')
            .ok_or_else(|| io::Error::other("bad worktree ref"))?;
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(io::Error::other("bad worktree object ID"));
        }
        let commits = git(
            host,
            wt,
            &[
                "rev-list",
                "--max-count=1",
                id,
                "--not",
                "--branches",
                "--tags",
                "--remotes",
                "--glob=refs/amateras/archive/*",
            ],
        )?;
        if !commits.trim().is_empty() {
            private.push(name.to_owned());
        }
    }
    Ok(private)
}

pub type Blocker = (&'static str, String);

pub fn removal_blocker(
    host: &impl RetentionHost,
    wt: &Path,
    skipped: &[Value],
    gitlinks: bool,
) -> Option<Blocker> {
    let check = || -> io::Result<Option<Blocker>> {
        if let Some(why) = host.submodule_work(wt, gitlinks)?.filter(|s| !s.is_empty()) {
            return Ok(Some((KEEP_SUBMODULE_WORK, why)));
        }
        let scan = scan_tree(host, wt)?;
        if let Some(first) = scan.embedded.first() {
            return Ok(Some((
                KEEP_UNARCHIVABLE,
                format!("embedded repository {first} cannot be archived"),
            )));
        }
        if !scan.blind.is_empty() {
            return Ok(Some((
                KEEP_UNARCHIVABLE,
                format!("ignored files: {}", scan.blind),
            )));
        }
        let refs = private_worktree_refs(host, wt)?;
        if !refs.is_empty() {
            return Ok(Some((
                KEEP_WORKTREE_REFS,
                format!(
                    "per-worktree ref {} holds commits no branch has",
                    named(&refs)
                ),
            )));
        }
        if !skipped.is_empty() {
            let paths: Vec<_> = skipped
                .iter()
                .map(|v| v["path"].as_str().unwrap_or("?").to_owned())
                .collect();
            return Ok(Some((
                KEEP_LARGE_UNTRACKED,
                format!(
                    "untracked file(s) over the archive size cap: {}",
                    named(&paths)
                ),
            )));
        }
        Ok(None)
    };
    check().unwrap_or_else(|e| {
        Some((
            KEEP_UNARCHIVABLE,
            format!("could not verify the tree is safe to remove: {e}"),
        ))
    })
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    Scan {
        embedded => [],
        entries => 0,
        blind => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Local(&'static str);
    impl RetentionHost for Local {
        fn git(&self, _: &Path, args: &[&str], _: &[u8], _: Duration) -> io::Result<String> {
            Ok(match args[0] {
                "ls-files" if args[1] == "-v" => "S 100644 abc 0\tmissing\0h 100644 abc 0\tgone\0",
                "ls-files" if args.contains(&"--ignored") => self.0,
                "for-each-ref" => "refs/bisect/first\0abc\n",
                "rev-list" => "abc\n",
                _ => "",
            }
            .into())
        }
        fn submodule_work(&self, _: &Path, gitlinks: bool) -> io::Result<Option<String>> {
            Ok(gitlinks.then(|| "submodule".into()))
        }
    }

    #[test]
    fn embedded_repos_in_ignored_stores_block_removal() -> io::Result<()> {
        let wt = std::env::temp_dir().join(format!("amateras-retain-{}", std::process::id()));
        fs::create_dir(&wt)?;
        fs::create_dir_all(wt.join(".venv/src/tool/.git"))?;
        let host = Local(".venv/\0");
        let dirs = disposable_dirs(&host, &wt)?;
        assert_eq!(dirs[0].1, "embedded repository .venv/src/tool");
        assert_eq!(
            removal_blocker(&host, &wt, &[], false).unwrap().0,
            KEEP_UNARCHIVABLE
        );
        assert_eq!(
            removal_blocker(&host, &wt, &[], true).unwrap().0,
            KEEP_SUBMODULE_WORK
        );
        assert_eq!(hidden_index_edits(&host, &wt)?, vec!["gone"]);
        fs::remove_dir_all(wt)
    }

    #[test]
    fn private_refs_and_unsafe_paths_fail_closed() {
        let wt = Path::new(".");
        assert_eq!(
            removal_blocker(&Local(""), wt, &[], false).unwrap().0,
            KEEP_WORKTREE_REFS
        );
        let host = Local("../node_modules/\0");
        assert_eq!(
            removal_blocker(&host, wt, &[], false).unwrap().0,
            KEEP_UNARCHIVABLE
        );
    }
}
