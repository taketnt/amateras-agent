//! Checked checkpoint history rewrites. Hold the store lease for a whole mutation.
use rusqlite::{Connection, OpenFlags};
use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

pub const GC_PENDING_NAME: &str = ".gc-pending";
pub const REFS_PREFIX: &str = "refs/amateras";
pub const GIT_TIMEOUT: u64 = 30;

pub fn project_ref(root: &Path) -> io::Result<String> {
    Ok(super::manager::ref_name(&super::manager::project_hash(
        root,
    )?))
}

pub fn store_lock_path(base: &Path) -> io::Result<PathBuf> {
    let base = if base.try_exists()? {
        base.canonicalize()?
    } else {
        let name = base
            .file_name()
            .ok_or_else(|| io::Error::other("Invalid checkpoint base"))?;
        base.parent().unwrap().canonicalize()?.join(name)
    };
    let name = base
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| io::Error::other("Invalid checkpoint base"))?;
    Ok(base.with_file_name(format!(".{name}.lock")))
}

pub struct StoreLock(Connection);
impl Drop for StoreLock {
    fn drop(&mut self) {
        let _ = self.0.execute_batch("ROLLBACK");
    }
}

pub fn store_lock(base: &Path) -> io::Result<StoreLock> {
    let base = std::path::absolute(base)?;
    if base.is_symlink() {
        return Err(io::Error::other("Invalid checkpoint base"));
    }
    fs::create_dir_all(
        base.parent()
            .ok_or_else(|| io::Error::other("Invalid checkpoint base"))?,
    )?;
    let path = store_lock_path(&base)?;
    let mut opts = fs::OpenOptions::new();
    opts.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    match opts.open(&path) {
        Ok(_) => (),
        Err(e)
            if e.kind() == io::ErrorKind::AlreadyExists && path.symlink_metadata()?.is_file() => {}
        Err(e) => return Err(e),
    }
    let db = Connection::open_with_flags(
        crate::amateras_constants::resolve_parent(&path).map_err(io::Error::other)?,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
    .map_err(io::Error::other)?;
    db.busy_timeout(Duration::ZERO).map_err(io::Error::other)?;
    db.execute_batch("BEGIN IMMEDIATE").map_err(|e| {
        io::Error::other(format!(
            "checkpoint store is busy: {} ({e})",
            base.display()
        ))
    })?;
    Ok(StoreLock(db))
}

pub trait Git {
    fn run(
        &self,
        store: Option<&Path>,
        cwd: &Path,
        args: &[&str],
        env: &[(&str, &str)],
        timeout: u64,
    ) -> io::Result<Vec<u8>>;
}

/// Supply an absolute, trusted Git executable. No system or user Git configuration.
pub struct LocalGit(pub PathBuf);

impl Git for LocalGit {
    fn run(
        &self,
        store: Option<&Path>,
        cwd: &Path,
        args: &[&str],
        env: &[(&str, &str)],
        timeout: u64,
    ) -> io::Result<Vec<u8>> {
        if !self.0.is_absolute() || args.is_empty() {
            return Err(io::Error::other(
                "Expected absolute Git executable and command",
            ));
        }
        let null = if cfg!(windows) { "NUL" } else { "/dev/null" };
        let mut cmd = Command::new(&self.0);
        cmd.env_clear()
            .current_dir(cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for key in ["PATH", "SystemRoot", "TEMP", "TMP", "TMPDIR"] {
            if let Some(value) = std::env::var_os(key) {
                cmd.env(key, value);
            }
        }
        cmd.env("GIT_CONFIG_SYSTEM", null)
            .env("GIT_CONFIG_GLOBAL", null)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_LITERAL_PATHSPECS", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_ALLOW_PROTOCOL", "")
            .env("GIT_AUTHOR_NAME", "Amateras")
            .env("GIT_AUTHOR_EMAIL", "checkpoints@localhost")
            .env("GIT_COMMITTER_NAME", "Amateras")
            .env("GIT_COMMITTER_EMAIL", "checkpoints@localhost")
            .args([
                "-c",
                &format!("core.hooksPath={null}"),
                "-c",
                "gc.autoDetach=false",
            ]);
        if let Some(dir) = store {
            cmd.env("GIT_DIR", dir.canonicalize()?)
                .env("GIT_WORK_TREE", cwd.canonicalize()?);
        } else if let Some(parent) = cwd.canonicalize()?.parent() {
            cmd.env("GIT_CEILING_DIRECTORIES", parent);
        }
        for &(k, v) in env {
            cmd.env(k, v);
        }
        let mut child = cmd.args(args).spawn()?;
        fn drain(mut pipe: impl Read + Send + 'static) -> thread::JoinHandle<io::Result<Vec<u8>>> {
            thread::spawn(move || {
                let mut bytes = Vec::new();
                pipe.read_to_end(&mut bytes)?;
                Ok(bytes)
            })
        }
        let out = drain(child.stdout.take().unwrap());
        let err = drain(child.stderr.take().unwrap());
        let start = Instant::now();
        let status = loop {
            if let Some(s) = child.try_wait()? {
                break s;
            }
            if start.elapsed() >= Duration::from_secs(timeout) {
                let _ = child.kill();
                let _ = child.wait();
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!("git {} timed out", args[0]),
                ));
            }
            thread::sleep(Duration::from_millis(5));
        };
        let out = out
            .join()
            .map_err(|_| io::Error::other("Git stdout failed"))??;
        let err = err
            .join()
            .map_err(|_| io::Error::other("Git stderr failed"))??;
        if status.success() || (args[0] == "diff" && status.code() == Some(1)) {
            Ok(out)
        } else {
            Err(io::Error::other(format!(
                "checkpoint {} failed: {}",
                args[0],
                String::from_utf8_lossy(&err).trim()
            )))
        }
    }
}

pub fn dir_size(dir: &Path) -> io::Result<u64> {
    let mut total = 0u64;
    if !dir.try_exists()? {
        return Ok(0);
    }
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        if ty.is_dir() {
            total = total.saturating_add(dir_size(&entry.path())?);
        }
        if ty.is_file() {
            total = total.saturating_add(entry.metadata()?.len());
        }
    }
    Ok(total)
}

pub struct Pruner<'a> {
    pub git: &'a dyn Git,
    pub store: &'a Path,
    pub cwd: &'a Path,
    pub timeout: u64,
    pub refs_prefix: &'a str,
    pub dir_size: &'a dyn Fn(&Path) -> io::Result<u64>,
}

impl<'a> Pruner<'a> {
    pub fn new(git: &'a dyn Git, store: &'a Path, cwd: &'a Path) -> Self {
        Self {
            git,
            store,
            cwd,
            timeout: GIT_TIMEOUT,
            refs_prefix: REFS_PREFIX,
            dir_size: &dir_size,
        }
    }

    fn command(&self, args: &[&str], env: &[(&str, &str)]) -> io::Result<String> {
        let timeout = if args[0] == "gc" {
            self.timeout.saturating_mul(3)
        } else {
            self.timeout
        };
        let data = self
            .git
            .run(Some(self.store), self.cwd, args, env, timeout)?;
        Ok(String::from_utf8(data)
            .map_err(io::Error::other)?
            .trim_end_matches('\n')
            .to_owned())
    }

    pub fn reclaim(&self) -> io::Result<()> {
        self.command(&["reflog", "expire", "--expire=now", "--all"], &[])?;
        self.command(&["gc", "--prune=now", "--quiet"], &[])?;
        for name in ["refs/heads", "branches"] {
            fs::create_dir_all(self.store.join(name))?;
        }
        let _ = fs::remove_file(self.store.join(GC_PENDING_NAME));
        Ok(())
    }

    pub fn gc_pending(&self) -> bool {
        self.store.join(GC_PENDING_NAME).exists()
    }

    fn commits(&self, name: &str) -> io::Result<Vec<String>> {
        if !name.starts_with(&format!("{}/", self.refs_prefix)) {
            return Err(io::Error::other("Unexpected checkpoint reference"));
        }
        let text = self.command(&["rev-list", "--reverse", name], &[])?;
        if text.is_empty() {
            return Err(io::Error::other("No readable checkpoint history"));
        }
        Ok(text.lines().map(str::to_owned).collect())
    }

    fn rewrite(
        &self,
        name: &str,
        history: &[String],
        drop_count: usize,
        gc: bool,
    ) -> io::Result<()> {
        let mut parent = String::new();
        for sha in &history[drop_count..] {
            let metadata =
                self.command(&["log", "-1", "--format=%T%x00%aI%x00%cI%x00%B", sha], &[])?;
            let fields = metadata.splitn(4, '\0').collect::<Vec<_>>();
            let [tree, author, committer, body] = fields.as_slice() else {
                return Err(io::Error::other("Invalid checkpoint metadata"));
            };
            let mut args = vec!["commit-tree", *tree, "--no-gpg-sign", "-m", *body];
            if !parent.is_empty() {
                args.extend(["-p", parent.as_str()]);
            }
            parent = self.command(
                &args,
                &[
                    ("GIT_AUTHOR_DATE", author),
                    ("GIT_COMMITTER_DATE", committer),
                ],
            )?;
            if parent.is_empty() {
                return Err(io::Error::other(failures::PruneError::new(
                    "Missing checkpoint identity",
                )));
            }
        }
        if parent.is_empty() {
            return Err(io::Error::other(failures::PruneError::new(
                "Cannot remove the last checkpoint",
            )));
        }
        self.command(&["update-ref", name, &parent, history.last().unwrap()], &[])?;
        if gc {
            self.reclaim()?;
        } else {
            fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(false)
                .open(self.store.join(GC_PENDING_NAME))?;
        }
        Ok(())
    }

    pub fn trim(&self, name: &str, keep_count: usize) -> io::Result<()> {
        let history = self.commits(name)?;
        let n = history.len().saturating_sub(keep_count.max(1));
        if n > 0 {
            self.rewrite(name, &history, n, false)?;
        }
        Ok(())
    }

    fn refs(&self) -> io::Result<String> {
        self.command(
            &["for-each-ref", "--format=%(refname)", self.refs_prefix],
            &[],
        )
    }

    pub fn drop_one_round(&self, cap: u64) -> io::Result<bool> {
        if cap == 0 || self.gc_pending() || (self.dir_size)(self.store)? <= cap {
            return Ok(false);
        }
        let mut changed = false;
        for name in self.refs()?.lines() {
            let history = self.commits(name)?;
            if history.len() > 1 {
                self.rewrite(name, &history, 1, false)?;
                changed = true;
            }
        }
        Ok(changed)
    }

    pub fn enforce_size(&self, cap: u64) -> io::Result<bool> {
        if cap == 0 || (self.dir_size)(self.store)? <= cap {
            return Ok(true);
        }
        self.reclaim()?;
        if (self.dir_size)(self.store)? <= cap {
            return Ok(true);
        }
        let refs = self.refs()?;
        for _ in 0..20 {
            let mut changed = false;
            for name in refs.lines() {
                let history = self.commits(name)?;
                if history.len() > 1 {
                    self.rewrite(name, &history, 1, true)?;
                    changed = true;
                    if (self.dir_size)(self.store)? <= cap {
                        return Ok(true);
                    }
                }
            }
            if !changed {
                break;
            }
        }
        Ok(false)
    }
}

crate::native::failure::named! {
    PruneError: ["RuntimeError", "Exception"],
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use std::hash::{BuildHasher, RandomState};
    pub struct Tmp(pub PathBuf);
    impl Tmp {
        pub fn new() -> Self {
            let p = std::env::temp_dir().join(format!(
                "aa-checkpoints-{:x}",
                RandomState::new().hash_one(0)
            ));
            fs::create_dir(&p).unwrap();
            Self(p)
        }
    }
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    pub struct MockGit;
    impl Git for MockGit {
        fn run(
            &self,
            _: Option<&Path>,
            _: &Path,
            args: &[&str],
            env: &[(&str, &str)],
            _: u64,
        ) -> io::Result<Vec<u8>> {
            Ok(match args[0] {
                "for-each-ref" => b"refs/amateras/a\n".to_vec(),
                "rev-list" => b"first\nsecond\n".to_vec(),
                "log" => {
                    assert_eq!(args[3], "second");
                    b"tree\0author\0commit\0body\nline".to_vec()
                }
                "commit-tree" => {
                    assert_eq!(args[4], "body\nline");
                    assert_eq!(env[1].1, "commit");
                    b"new".to_vec()
                }
                "update-ref" => {
                    assert_eq!(args[2..], ["new", "second"]);
                    Vec::new()
                }
                "reflog" | "gc" => Vec::new(),
                _ => panic!("unexpected Git command {args:?}"),
            })
        }
    }
    #[test]
    fn contention_survives_removal_of_the_store() {
        let tmp = Tmp::new();
        let base = tmp.0.join("base");
        fs::create_dir(&base).unwrap();
        let lock = store_lock(&base).unwrap();
        fs::remove_dir(&base).unwrap();
        assert!(store_lock(&base).is_err());
        drop(lock);
        assert!(store_lock(&base).is_ok());
    }
    #[test]
    fn keep_newest_and_wait_for_gc_before_dropping_again() {
        let tmp = Tmp::new();
        let mut pruner = Pruner::new(&MockGit, &tmp.0, &tmp.0);
        pruner.dir_size = &|_| Ok(100);
        pruner.trim("refs/amateras/a", 0).unwrap();
        assert!(!pruner.drop_one_round(1).unwrap());
        pruner.reclaim().unwrap();
        assert!(pruner.drop_one_round(1).unwrap());
        assert!(tmp.0.join("refs/heads").is_dir());
    }
}
