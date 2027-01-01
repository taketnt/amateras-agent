//! Literal, single-file checkpoint history and verified rollback.
use super::{
    manager::store_path,
    pruning::{project_ref, store_lock, Git, GIT_TIMEOUT},
};
use sha2::{Digest, Sha256};
use std::{
    fs,
    hash::{BuildHasher, RandomState},
    io::{self, Write},
    path::{Component, Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq)]
pub struct FileVersion {
    pub hash: String,
    pub timestamp: f64,
    pub reason: String,
    pub blob: String,
}

fn invalid(msg: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        failures::FileVersionError::new(msg),
    )
}
fn hash(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}
fn regular(mode: &str) -> bool {
    matches!(mode, "100644" | "100755")
}
fn relative(root: &Path, working: &Path, path: &Path) -> io::Result<PathBuf> {
    let name = if path.is_absolute() {
        path.strip_prefix(working)
            .or_else(|_| path.strip_prefix(root))
            .map_err(|_| invalid("This file is outside the session's folder."))?
    } else {
        path
    };
    let mut target = root.to_owned();
    for component in name.components() {
        match component {
            Component::CurDir => continue,
            Component::Normal(name) => target.push(name),
            _ => return Err(invalid("This is not a valid file path.")),
        }
        if target.symlink_metadata()?.is_symlink() {
            return Err(invalid("Symbolic links have no file versions."));
        }
    }
    if target == root || !target.canonicalize()?.starts_with(root) {
        return Err(invalid("This is not a valid file path."));
    }
    Ok(target)
}

pub fn parse_versions(log: &[u8]) -> io::Result<Vec<FileVersion>> {
    let mut out = Vec::new();
    for entry in String::from_utf8_lossy(log).split('\0').skip(1) {
        let (head, changes) = entry.split_once('\n').unwrap_or((entry, ""));
        let mut fields = head.splitn(3, ' ');
        let commit = fields.next().unwrap_or_default();
        let taken = fields
            .next()
            .and_then(|s| s.parse::<f64>().ok())
            .ok_or_else(|| invalid("Invalid checkpoint timestamp"))?;
        let reason = fields.next().unwrap_or_default();
        let Some(raw) = changes.lines().find(|s| s.starts_with(':')) else {
            continue;
        };
        let row: Vec<_> = raw.split('\t').next().unwrap().split_whitespace().collect();
        if row.len() >= 4 && regular(row[1]) && row[2] != row[3] {
            out.push(FileVersion {
                hash: commit.into(),
                timestamp: taken,
                reason: reason.into(),
                blob: row[3].into(),
            });
        }
    }
    Ok(out)
}

/// The manager must count candidates afresh before taking this snapshot, and defer pruning.
/// Both operations are invoked under the exclusive store lease.
pub trait RestoreManager {
    fn take_unpruned(&mut self, root: &Path, reason: &str) -> io::Result<()>;
    fn prune(&mut self, store: &Path, root: &Path, reference: &str) -> io::Result<()>;
}

pub struct CheckpointedFile<'a> {
    git: &'a dyn Git,
    base: PathBuf,
    root: PathBuf,
    path: PathBuf,
    rel: String,
    reference: String,
}

impl<'a> CheckpointedFile<'a> {
    /// owner is the manager's working directory for this file, if already known.
    pub fn new(
        git: &'a dyn Git,
        base: &Path,
        working: &Path,
        path: &Path,
        owner: Option<&Path>,
    ) -> io::Result<Self> {
        let session = working.canonicalize()?;
        let path = relative(&session, working, path)?;
        let root = owner
            .map(Path::canonicalize)
            .transpose()?
            .filter(|r| r.starts_with(&session) && r.is_dir())
            .unwrap_or(session);
        let rel = path
            .strip_prefix(&root)
            .ok()
            .and_then(Path::to_str)
            .ok_or_else(|| invalid("Invalid checkpoint owner"))?
            .replace(std::path::MAIN_SEPARATOR, "/");
        let reference = project_ref(&root)?;
        let file = Self {
            git,
            base: std::path::absolute(base)?,
            root,
            path,
            rel,
            reference,
        };
        file.size()?;
        Ok(file)
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn relative_name(&self) -> &str {
        &self.rel
    }
    pub fn size(&self) -> io::Result<u64> {
        relative(&self.root, &self.root, &self.path)?;
        let info = self.path.symlink_metadata()?;
        if !info.is_file() {
            return Err(invalid("Only regular files have versions."));
        }
        Ok(info.len())
    }
    fn git(&self, args: &[&str]) -> io::Result<Vec<u8>> {
        self.git.run(
            Some(&store_path(&self.base)),
            &self.root,
            args,
            &[],
            GIT_TIMEOUT,
        )
    }
    fn tip(&self) -> io::Result<String> {
        let store = store_path(&self.base);
        if !store.join("HEAD").try_exists()? {
            return Ok(String::new());
        }
        let tip = self.git(&["for-each-ref", "--format=%(objectname)", &self.reference])?;
        Ok(String::from_utf8_lossy(&tip).trim().into())
    }
    pub fn versions(&self) -> io::Result<Vec<FileVersion>> {
        let tip = self.tip()?;
        if tip.is_empty() {
            return Ok(Vec::new());
        }
        parse_versions(&self.git(&[
            "log",
            &tip,
            "--root",
            "--raw",
            "--no-abbrev",
            "--no-renames",
            "--no-color",
            "--format=%x00%H %at %s",
            "--",
            &self.rel,
        ])?)
    }
    pub fn select<'b>(
        &self,
        versions: &'b [FileVersion],
        commit: &str,
    ) -> io::Result<&'b FileVersion> {
        versions
            .iter()
            .find(|v| v.hash == commit)
            .ok_or_else(|| invalid("This version is no longer kept. Reload the file's versions."))
    }
    pub fn stored_size(&self, version: &FileVersion) -> io::Result<u64> {
        let bytes = self.git(&["cat-file", "-s", &version.blob])?;
        String::from_utf8_lossy(&bytes)
            .trim()
            .parse()
            .map_err(io::Error::other)
    }
    pub fn content(&self, blob: &str) -> io::Result<Vec<u8>> {
        if blob.is_empty() || !blob.bytes().all(|ch| ch.is_ascii_hexdigit()) {
            return Err(invalid("Invalid blob identity"));
        }
        self.git(&[
            "cat-file",
            "--filters",
            &format!("--path={}", self.rel),
            blob,
        ])
    }
    pub fn matching<'b>(
        &self,
        versions: &'b [FileVersion],
        digest: &str,
    ) -> io::Result<Option<&'b FileVersion>> {
        self.size()?;
        let raw = self.git(&[
            "hash-object",
            &format!("--path={}", self.rel),
            "--",
            &self.rel,
        ])?;
        let blob = String::from_utf8_lossy(&raw);
        if let Some(version) = versions.iter().find(|v| v.blob == blob.trim()) {
            if hash(&self.content(&version.blob)?) == digest {
                return Ok(Some(version));
            }
        }
        Ok(None)
    }
    pub fn digest(&self) -> io::Result<String> {
        self.size()?;
        let mut hasher = Sha256::new();
        io::copy(&mut fs::File::open(&self.path)?, &mut hasher)?;
        Ok(format!("{:x}", hasher.finalize()))
    }
    pub fn diff(&self, current: &[u8], selected: &[u8]) -> io::Result<String> {
        let scratch = std::env::temp_dir().join(format!(
            "amateras-file-version-{:x}",
            RandomState::new().hash_one(0)
        ));
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&scratch)?;
        let result = (|| {
            fs::write(scratch.join("current"), current)?;
            fs::write(scratch.join("selected"), selected)?;
            let bytes = self.git.run(
                None,
                &scratch,
                &[
                    "diff",
                    "--no-index",
                    "--no-ext-diff",
                    "--no-textconv",
                    "--no-color",
                    "--text",
                    "--",
                    "current",
                    "selected",
                ],
                &[],
                GIT_TIMEOUT,
            )?;
            let out = String::from_utf8(bytes).map_err(io::Error::other)?;
            Ok(out
                .find("\n@@ ")
                .map(|i| format!("--- a/{0}\n+++ b/{0}{1}", self.rel, &out[i..]))
                .unwrap_or_default())
        })();
        let _ = fs::remove_dir_all(&scratch);
        result
    }
    fn unchanged(&self, expected: &str) -> io::Result<()> {
        if self.digest()? != expected {
            return Err(invalid(
                "The file changed on disk since you opened this version. Compare it again.",
            ));
        }
        Ok(())
    }
    fn backed_up(&self, expected: &str) -> io::Result<bool> {
        let tip = self.tip()?;
        if tip.is_empty() {
            return Ok(false);
        }
        let row = self.git(&["ls-tree", &tip, "--", &self.rel])?;
        let entry = String::from_utf8_lossy(&row);
        let fields: Vec<_> = entry
            .split('\t')
            .next()
            .unwrap()
            .split_whitespace()
            .collect();
        Ok(fields.len() == 3 && regular(fields[0]) && hash(&self.content(fields[2])?) == expected)
    }
    pub fn restore(
        &self,
        manager: &mut dyn RestoreManager,
        commit: &str,
        expected: &str,
    ) -> io::Result<()> {
        let _guard = store_lock(&self.base)?;
        self.unchanged(expected)?;
        let versions = self.versions()?;
        let selected = self.content(&self.select(&versions, commit)?.blob)?;
        let wanted = hash(&selected);
        if wanted == expected {
            return Ok(());
        }
        let reason = format!(
            "pre-rollback snapshot (restoring {} to {:.8})",
            self.rel, commit
        );
        manager.take_unpruned(&self.root, &reason)?;
        if !self.backed_up(expected)? {
            return Err(invalid(
                "The current file could not be backed up, so it was not replaced.",
            ));
        }
        self.replace(&selected, expected)?;
        if self.digest()? != wanted {
            return Err(io::Error::other(
                "The restored file does not match the selected version.",
            ));
        }
        manager.prune(&store_path(&self.base), &self.root, &self.reference)
    }
    fn replace(&self, data: &[u8], expected: &str) -> io::Result<()> {
        let tmp = self
            .path
            .with_file_name(format!(".restore-{:x}", RandomState::new().hash_one(0)));
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts.open(&tmp)?;
        let result = (|| {
            file.write_all(data)?;
            let info = self.path.symlink_metadata()?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::{chown, MetadataExt};
                let fresh = file.metadata()?;
                if info.uid() != fresh.uid() || info.gid() != fresh.gid() {
                    chown(&tmp, Some(info.uid()), Some(info.gid()))?;
                }
            }
            file.set_permissions(info.permissions())?;
            file.sync_all()?;
            drop(file);
            self.unchanged(expected)?;
            fs::rename(&tmp, &self.path)
        })();
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        result
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    FileVersion {
        hash,
        timestamp,
        reason,
        blob,
    }
}

crate::native::failure::named! {
    FileVersionError: ["ValueError", "Exception"],
}

#[cfg(test)]
mod tests {
    use super::super::pruning::tests::{MockGit, Tmp};
    use super::*;
    #[test]
    fn history_ignores_deletions_mode_changes_and_links() {
        let versions = parse_versions(b"\0a 5 new content\n:0 100644 0 aa A\tfile\n\0b 4 mode\n:100644 100755 aa aa M\tfile\n\0c 3 link\n:0 120000 0 ff A\tfile\n\0d 2 deleted\n:100644 000000 aa 0 D\tfile").unwrap();
        assert_eq!(versions.len(), 1);
        assert_eq!(versions[0].reason, "new content");
    }
    #[test]
    fn path_is_literal_and_stale_comparison_cannot_replace_it() {
        let tmp = Tmp::new();
        let root = &tmp.0;
        let path = root.join("a[1].txt");
        fs::write(&path, b"current").unwrap();
        let file = CheckpointedFile::new(&MockGit, &root.join("base"), root, &path, None).unwrap();
        assert_eq!(file.relative_name(), "a[1].txt");
        assert!(relative(root, root, Path::new("../escape")).is_err());
        assert!(file.replace(b"older", &hash(b"stale")).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"current");
        file.replace(b"older", &hash(b"current")).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"older");
    }
}
