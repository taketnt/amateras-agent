//! Pre-open checks, file-generation diagnostics and explicit offline recovery tools.
use super::{
    common::{canonical, fts_rebuild_admission, stat_db_file_identity},
    errors::StateError,
    guard::check_test_isolation,
    holders::{self, canonical_sqlite_path, sqlite_family, with_suffix},
    lockguard::{own_descriptors, Identity},
};
use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub const SQLITE_HEADER_BYTES: usize = 100;
pub const RETIRED_GENERATION_DIR_SUFFIX: &str = ".retired-wal-";
pub const RETIRED_GENERATION_MANIFEST: &str = "manifest.json";
pub const RETIRED_GENERATION_MANIFEST_VERSION: u32 = 1;
pub const RETIRED_GENERATION_MAIN_IMAGE_MAX_BYTES: u64 = 512 * 1024 * 1024;
const MAGIC: &[u8] = b"SQLite format 3\0";
pub(super) fn stamp() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
}
pub fn refuse_planted_state_db_link(path: &Path) -> io::Result<()> {
    let st = match path.symlink_metadata() {
        Ok(st) => st,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    if !st.is_symlink() {
        return Ok(());
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::MetadataExt;
        let status = fs::read_to_string("/proc/self/status")?;
        let uid = status.lines().find_map(|l| {
            l.strip_prefix("Uid:")?
                .split_whitespace()
                .nth(1)?
                .parse::<u32>()
                .ok()
        });
        if uid == Some(st.uid()) && uid == Some(path.metadata()?.uid()) {
            return Ok(());
        }
    }
    Err(io::Error::new(
        io::ErrorKind::PermissionDenied,
        "untrusted database link",
    ))
}
pub fn parse_sqlite_header(header: &[u8]) -> Value {
    if header.len() < SQLITE_HEADER_BYTES || !header.starts_with(MAGIC) {
        return json!({"valid":false});
    }
    let page_size = u16::from_be_bytes([header[16], header[17]]) as u32;
    let word =
        |i: usize| u32::from_be_bytes([header[i], header[i + 1], header[i + 2], header[i + 3]]);
    json!({"valid":true,"page_size":if page_size==1{65536}else{page_size},
        "change_counter":word(24),"page_count":word(28),"user_version":word(60),
        "application_id":word(68),"version_valid_for":word(92)})
}
/// Never open and close a second handle on an inode already used by SQLite:
/// on POSIX that can drop the current process's record locks.
pub fn preopen_header(path: &Path, probe_bytes: usize) -> io::Result<Option<Vec<u8>>> {
    refuse_planted_state_db_link(path)?;
    if !path.is_file() || !holders::in_process_state_db_holders(path).is_empty() {
        return Ok(None);
    }
    let mut bytes = vec![];
    File::open(path)?
        .take(probe_bytes.clamp(16, 1024 * 1024) as u64)
        .read_to_end(&mut bytes)?;
    Ok((!bytes.is_empty()).then_some(bytes))
}
pub fn read_sqlite_application_id(path: &Path) -> Option<u32> {
    let bytes = preopen_header(path, 100).ok()??;
    parse_sqlite_header(&bytes)["application_id"]
        .as_u64()
        .map(|v| v as u32)
}
pub fn is_zeroed_state_db(path: &Path) -> bool {
    preopen_header(path, 100)
        .ok()
        .flatten()
        .is_some_and(|b| b.iter().all(|v| *v == 0))
}
pub fn has_invalid_sqlite_header_preopen(path: &Path) -> bool {
    preopen_header(path, 100)
        .ok()
        .flatten()
        .is_some_and(|b| !b.starts_with(b"SQLite format 3"))
}
pub fn stat_sqlite_sidecar_identity(path: &Path) -> BTreeMap<String, Identity> {
    ["-wal", "-shm"]
        .into_iter()
        .filter_map(|s| Some((s.into(), stat_db_file_identity(&with_suffix(path, s))?)))
        .collect()
}
pub fn watched_sqlite_sidecar_paths(path: &Path) -> BTreeSet<PathBuf> {
    let mut paths = BTreeSet::new();
    let mut bases = vec![canonical_sqlite_path(path), canonical(path)];
    if let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
        bases.push(canonical(parent).join(name))
    }
    for base in bases {
        for suffix in ["-wal", "-shm"] {
            paths.insert(with_suffix(&base, suffix));
        }
    }
    paths
}
pub fn iter_deleted_sqlite_sidecar_holders(path: &Path) -> io::Result<Vec<(u32, PathBuf)>> {
    if cfg!(target_os = "macos") {
        return super::darwinfds::scan_sidecar_holders(path);
    }
    if !cfg!(target_os = "linux") {
        return Ok(vec![]);
    }
    let watched = watched_sqlite_sidecar_paths(path);
    let mut out = Vec::new();
    for pid in holders::proc_pids()? {
        let Ok(fds) = super::readpool::proc_fd_targets(pid) else {
            continue;
        };
        for (target, fd) in fds {
            if !target.to_string_lossy().ends_with(" (deleted)") {
                continue;
            }
            let normal = canonical_sqlite_path(&target);
            if !watched.contains(&normal) || fs::read_link(&fd).ok().as_ref() != Some(&target) {
                continue;
            }
            let id = stat_db_file_identity(&fd);
            if id.is_some() && id != stat_db_file_identity(&normal) {
                out.push((pid, target));
            }
        }
    }
    Ok(out)
}
pub fn refuse_deleted_wal_generation(path: &Path) -> Result<(), StateError> {
    if iter_deleted_sqlite_sidecar_holders(path).is_ok_and(|v| v.is_empty()) {
        Ok(())
    } else {
        Err(StateError::DeletedWalGeneration)
    }
}
pub fn count_db_holders(path: &Path) -> Option<usize> {
    let mut pids = BTreeSet::new();
    for (pid, _) in holders::foreign_state_db_holders(path)
        .into_iter()
        .chain(holders::in_process_state_db_holders(path))
    {
        if pid < 0 {
            return None;
        }
        pids.insert(pid);
    }
    Some(pids.len())
}
pub fn is_inactive_orphan_desktop_holder(
    ppid: u32,
    age_seconds: f64,
    min_age_seconds: f64,
    ephemeral: bool,
    states: &[String],
) -> bool {
    ppid <= 1
        && age_seconds >= min_age_seconds
        && ephemeral
        && !states.iter().any(|v| v == "ESTABLISHED")
}
pub(super) fn private_directory(p: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(p)
}
pub(super) fn new_file(path: &Path) -> io::Result<File> {
    let mut op = OpenOptions::new();
    op.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        op.mode(0o600);
    }
    op.open(path)
}
pub(super) fn copy_snapshot_file(
    src: &Path,
    dest: &Path,
    expected: Option<Identity>,
) -> io::Result<Value> {
    let mut input = File::open(src)?;
    let before = input.metadata()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if expected.is_some_and(|id| id != (before.dev(), before.ino())) {
            return Err(io::Error::other("source inode changed"));
        }
    }
    #[cfg(not(unix))]
    let _ = expected;
    if !before.is_file() {
        return Err(io::Error::other("expected a regular database file"));
    }
    let mut output = new_file(dest)?;
    let mut digest = Sha256::new();
    let mut remaining = before.len();
    let mut buf = vec![0u8; 1024 * 1024];
    while remaining > 0 {
        let n = remaining.min(buf.len() as u64) as usize;
        input.read_exact(&mut buf[..n])?;
        output.write_all(&buf[..n])?;
        digest.update(&buf[..n]);
        remaining -= n as u64;
    }
    let after = input.metadata()?;
    if after.len() != before.len() || before.modified().ok() != after.modified().ok() {
        return Err(io::Error::other("file changed during snapshot"));
    }
    output.sync_all()?;
    Ok(
        json!({"size":before.len(),"sha256":format!("{:x}",digest.finalize()),"file":dest.file_name().unwrap_or_default().to_string_lossy()}),
    )
}
/// Capture only a verified, retired WAL descriptor. Never attach the archived
/// frames to the live file or guess a generation using a sidecar filename.
pub fn capture_retired_wal_generation(
    path: &Path,
    ids: &BTreeMap<String, Identity>,
    trigger: &str,
) -> io::Result<PathBuf> {
    check_test_isolation(path)?;
    let descriptors =
        own_descriptors().ok_or_else(|| io::Error::other("descriptor identities unavailable"))?;
    let wal = *ids
        .get("-wal")
        .ok_or_else(|| io::Error::other("missing WAL identity"))?;
    if stat_db_file_identity(&with_suffix(path, "-wal")) == Some(wal) {
        return Err(io::Error::other("WAL is still current"));
    }
    let final_dir = with_suffix(
        path,
        &format!(
            "{RETIRED_GENERATION_DIR_SUFFIX}{}-{}",
            stamp(),
            std::process::id()
        ),
    );
    let staging = with_suffix(&final_dir, ".partial");
    private_directory(&staging)?;
    let mut manifest = json!({"version":RETIRED_GENERATION_MANIFEST_VERSION,"database":path,"trigger":trigger,
        "pid":std::process::id(),"sqlite":rusqlite::version(),"path_generation_at_capture":stat_sqlite_sidecar_identity(path),
        "shm":null,"wal":null,"main":null});
    for suffix in ["-wal", "-shm"] {
        let Some(&id) = ids.get(suffix) else { continue };
        if suffix == "-shm" && stat_db_file_identity(&with_suffix(path, suffix)) == Some(id) {
            continue;
        }
        let Some((fd, _)) = descriptors.iter().find(|(_, v)| *v == id) else {
            if suffix == "-wal" {
                return Err(io::Error::other("retired WAL is not held"));
            }
            continue;
        };
        let src = PathBuf::from(format!("/proc/self/fd/{fd}"));
        let name = with_suffix(path, suffix);
        let mut data = copy_snapshot_file(
            &src,
            &staging.join(name.file_name().unwrap_or_default()),
            Some(id),
        )?;
        data["identity"] = json!(id);
        manifest[&suffix[1..]] = data;
    }
    let mut out = new_file(&staging.join(RETIRED_GENERATION_MANIFEST))?;
    out.write_all(&serde_json::to_vec_pretty(&manifest).map_err(io::Error::other)?)?;
    out.sync_all()?;
    drop(out);
    fs::rename(&staging, &final_dir)?;
    Ok(final_dir)
}
pub fn quarantine_invalid_state_db(path: &Path) -> io::Result<Option<PathBuf>> {
    check_test_isolation(path)?;
    if !path.try_exists()? {
        return Ok(None);
    }
    if path.symlink_metadata()?.is_symlink() {
        return Err(io::Error::other("cannot quarantine a symlink"));
    }
    let _guard = fts_rebuild_admission(Some(path), Some(Duration::from_secs(5)))
        .ok_or_else(|| io::Error::from(io::ErrorKind::WouldBlock))?;
    if count_db_holders(path) != Some(0) || refuse_deleted_wal_generation(path).is_err() {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    let id = stat_db_file_identity(path);
    if id.is_none() || !has_invalid_sqlite_header_preopen(path) {
        return Ok(None);
    }
    let kind = if is_zeroed_state_db(path) {
        "zeroed"
    } else {
        "notadb"
    };
    let dest = with_suffix(
        path,
        &format!(".{kind}-{}-{}.bak", stamp(), std::process::id()),
    );
    if stat_db_file_identity(path) != id || count_db_holders(path) != Some(0) {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    let mut moved: Vec<(PathBuf, PathBuf)> = vec![];
    for (src, to) in sqlite_family(path).into_iter().zip(sqlite_family(&dest)) {
        let result = (|| -> io::Result<bool> {
            if !src.try_exists()? {
                return Ok(false);
            }
            if !src.symlink_metadata()?.is_file() {
                return Err(io::Error::other("unexpected sidecar type"));
            }
            fs::hard_link(&src, &to)?;
            fs::remove_file(&src)?;
            Ok(true)
        })();
        match result {
            Ok(true) => moved.push((src, to)),
            Ok(false) => {}
            Err(e) => {
                for (from, to) in moved.into_iter().rev() {
                    if fs::hard_link(&to, &from).is_ok() {
                        let _ = fs::remove_file(to);
                    }
                }
                return Err(e);
            }
        }
    }
    Ok(Some(dest))
}
pub fn collect_state_db_stats(path: &Path) -> Value {
    let mut stats =
        json!({"wal_size_bytes":with_suffix(path,"-wal").metadata().map(|m|m.len()).unwrap_or(0)});
    for k in [
        "page_count",
        "page_size",
        "freelist_count",
        "logical_size_bytes",
        "journal_mode",
        "messages",
        "sessions",
        "fts_tables",
        "fts_storage_version",
        "fts_storage_upgrade_needed",
        "fts_teardown_pending",
        "fts_rebuild_pending",
        "fts_rebuild_high_water",
        "fts_rebuild_progress",
        "fts_rebuild_deferral",
    ] {
        stats[k] = Value::Null;
    }
    if refuse_planted_state_db_link(path).is_err() || check_test_isolation(path).is_err() {
        return stats;
    }
    let Ok(db) = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY) else {
        return stats;
    };
    let _ = db.busy_timeout(Duration::from_secs(2));
    for name in ["page_count", "page_size", "freelist_count"] {
        stats[name] = json!(db
            .query_row(&format!("PRAGMA {name}"), [], |r| r.get::<_, u64>(0))
            .ok());
    }
    if let (Some(n), Some(size)) = (stats["page_count"].as_u64(), stats["page_size"].as_u64()) {
        stats["logical_size_bytes"] = json!(n.checked_mul(size));
    }
    stats["journal_mode"] = json!(db
        .query_row("PRAGMA journal_mode", [], |r| r.get::<_, String>(0))
        .ok());
    for name in ["messages", "sessions"] {
        stats[name] = json!(db
            .query_row(&format!("SELECT count(*) FROM {name}"), [], |r| r
                .get::<_, i64>(0))
            .ok());
    }
    for name in ["messages_fts", "messages_fts_trigram"] {
        stats["fts_tables"][name] = json!(db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?)",
                [name],
                |r| r.get::<_, bool>(0)
            )
            .ok());
    }
    let meta = |name: &str| {
        db.query_row("SELECT value FROM state_meta WHERE key=?", [name], |r| {
            r.get::<_, String>(0)
        })
        .ok()
    };
    for name in [
        "fts_storage_version",
        "fts_rebuild_high_water",
        "fts_rebuild_progress",
    ] {
        stats[name] = json!(meta(name).and_then(|s| s.parse::<i64>().ok()));
    }
    stats["fts_teardown_pending"]=json!(db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name GLOB 'fts_v22_trash_*')",[],|r|r.get::<_,bool>(0)).ok());
    stats["fts_rebuild_pending"] = json!(
        stats["fts_rebuild_progress"].as_i64().unwrap_or(0)
            < stats["fts_rebuild_high_water"].as_i64().unwrap_or(0)
    );
    stats["fts_rebuild_deferral"] = meta("fts_rebuild_deferral")
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .filter(Value::is_object)
        .unwrap_or_default();
    stats
}

crate::native::failure::named! {
    RetiredGenerationCaptureError: ["RuntimeError", "Exception"],
}

pub const HEADER_PROBE_LOCK_TIMEOUT: f64 = 0.1;
pub const CAPTURE_CHUNK_BYTES: usize = 8 * 1024 * 1024;

crate::native::inputs::required! {
    Stats {
        page_count,
        page_size,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    ConnectionStatuses {
        established ["ESTABLISHED"],
    }
}

crate::native::inputs::assign! {
    Manifest {
        set_main ["main"],
        set_shm ["shm"],
    }
    Stats {
        set_freelist_count ["freelist_count"],
        set_fts_rebuild_deferral ["fts_rebuild_deferral"],
        set_fts_rebuild_high_water ["fts_rebuild_high_water"],
        set_fts_rebuild_pending ["fts_rebuild_pending"],
        set_fts_rebuild_progress ["fts_rebuild_progress"],
        set_fts_storage_upgrade_needed ["fts_storage_upgrade_needed"],
        set_fts_storage_version ["fts_storage_version"],
        set_fts_tables ["fts_tables"],
        set_fts_teardown_pending ["fts_teardown_pending"],
        set_journal_mode ["journal_mode"],
        set_logical_size_bytes ["logical_size_bytes"],
        set_messages ["messages"],
        set_page_count ["page_count"],
        set_page_size ["page_size"],
        set_sessions ["sessions"],
        set_wal_size_bytes ["wal_size_bytes"],
    }
}
