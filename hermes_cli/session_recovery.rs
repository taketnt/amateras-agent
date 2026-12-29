//! Recovery opens a private copy, so SQLite cannot modify the original database or its sidecars.
use crate::persistence::{
    core::admin::{Facts, Progress, RecoveryOptions, SessionRecoveryError as Error},
    sqlite::admin::store::{ExclusiveLease, SQLiteStoreAdmin, StoreAdmin},
};
use serde_json::{json, Value};
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
const SUFFIXES: [&str; 4] = ["", "-wal", "-shm", "-journal"];
fn companion(path: &Path, suffix: &str) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(suffix);
    s.into()
}
fn destination(path: &Path) -> io::Result<PathBuf> {
    let path = if let Ok(s) = path.strip_prefix("~") {
        PathBuf::from(std::env::var_os("HOME").ok_or_else(|| io::Error::other("no home"))?).join(s)
    } else {
        path.to_path_buf()
    };
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .canonicalize()?;
    Ok(dir.join(
        path.file_name()
            .ok_or_else(|| io::Error::other("destination requires a file name"))?,
    ))
}
struct Workspace(PathBuf);
impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
impl Workspace {
    fn new(base: &Path) -> io::Result<Self> {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        for _ in 0..32 {
            let path = base.join(format!(
                ".amateras-recovery-{}-{}",
                std::process::id(),
                SEQ.fetch_add(1, Ordering::Relaxed)
            ));
            match builder.create(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
        Err(io::Error::other("cannot allocate recovery workspace"))
    }
}
fn snapshot(source: &Path, copy: &Path) -> Result<(), Error> {
    let mut originals = vec![];
    for suffix in SUFFIXES {
        let input = companion(source, suffix);
        let stat = match input.symlink_metadata() {
            Ok(m) => m,
            Err(e) if !suffix.is_empty() && e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
        };
        if !stat.is_file() {
            return Err(Error::Safety("non-regular recovery input".into()));
        }
        let mut reader = fs::File::open(&input)?;
        let mut writer = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(companion(copy, suffix))?;
        if io::copy(&mut reader, &mut writer)? != stat.len() {
            return Err(Error::Safety("recovery input changed".into()));
        }
        originals.push((input, stat.len(), stat.modified()?));
    }
    for suffix in SUFFIXES {
        let path = companion(source, suffix);
        let same = match path.symlink_metadata() {
            Ok(m) => m.is_file() && originals.contains(&(path, m.len(), m.modified()?)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                !originals.iter().any(|(p, _, _)| p == &path)
            }
            Err(e) => return Err(e.into()),
        };
        if !same {
            return Err(Error::Safety("database changed during snapshot".into()));
        }
    }
    Ok(())
}
pub fn inspect_session_database(source: &Path, work_dir: Option<&Path>) -> Result<Facts, Error> {
    recover_session_database(
        source,
        source,
        RecoveryOptions {
            inspect_only: true,
            work_dir,
            ..Default::default()
        },
        None,
        None,
    )
}
/// A host admission is required for publication. Keep the lease live through the final link.
pub trait Publication {
    fn admit(&self, source: &Path, output: &Path) -> Result<Box<dyn ExclusiveLease>, Error>;
}
pub fn recover_session_database(
    source: &Path,
    output: &Path,
    options: RecoveryOptions<'_>,
    mut progress: Progress<'_>,
    publication: Option<&dyn Publication>,
) -> Result<Facts, Error> {
    let source = source.canonicalize()?;
    let output = if options.inspect_only {
        source.clone()
    } else {
        destination(output)?
    };
    if !options.inspect_only
        && SUFFIXES.iter().any(|s| {
            SUFFIXES
                .iter()
                .any(|o| companion(&source, s) == companion(&output, o))
        })
    {
        return Err(Error::Safety("overlapping recovery paths".into()));
    }
    let _lease = if options.inspect_only {
        None
    } else {
        Some(
            publication
                .ok_or_else(|| Error::Safety("publication requires authorization".into()))?
                .admit(&source, &output)?,
        )
    };
    let base = options
        .work_dir
        .unwrap_or_else(|| output.parent().unwrap_or(Path::new(".")));
    let work = Workspace::new(base)?;
    let copy = work.0.join("copy.db");
    snapshot(&source, &copy)?;
    let rewrite = |row: &mut Facts| {
        row.insert("source".into(), json!(source));
        row.insert("output".into(), json!(output));
    };
    let mut report = SQLiteStoreAdmin::recover_transcripts(
        &copy,
        &output,
        options,
        Some(&mut |row| {
            if let Some(f) = progress.as_mut() {
                let mut r = row.clone();
                rewrite(&mut r);
                f(&r);
            }
        }),
    )?;
    rewrite(&mut report);
    Ok(report)
}
pub fn write_recovery_report(path: &Path, report: &Value) -> io::Result<PathBuf> {
    let out = destination(path)?;
    let mut options = OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.write(true).create_new(true).open(&out)?;
    serde_json::to_writer_pretty(&mut file, report)?;
    file.write_all(b"\n")?;
    file.sync_all()?;
    Ok(out)
}
#[test]
fn output_is_exclusive() {
    let w = Workspace::new(&std::env::temp_dir()).unwrap();
    let path = w.0.join("report.json");
    write_recovery_report(&path, &json!({"ok":true})).unwrap();
    assert_eq!(
        write_recovery_report(&path, &Value::Null)
            .unwrap_err()
            .kind(),
        io::ErrorKind::AlreadyExists
    );
    let original = fs::read(&path).unwrap();
    assert!(inspect_session_database(&path, None).is_err());
    assert_eq!(fs::read(&path).unwrap(), original);
    assert!(!companion(&path, "-wal").exists());
}
