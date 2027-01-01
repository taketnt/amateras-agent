//! Portable v1 boards. The approved host only encodes/decodes gzip streams.
//! No shell extraction, third-party schema installation, or network calls.
use super::{
    kanban_boards::Transfer,
    kanban_db_boards::{normalize_board_slug, Boards, DEFAULT_BOARD},
    kanban_db_connect::{check_write, init_db},
};
use crate::cron::jobs_time::now_epoch;
use rusqlite::{params, Connection, OpenFlags, TransactionBehavior};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};
pub const ARCHIVE_FORMAT: &str = "hermes-kanban-board";
pub const ARCHIVE_FORMAT_VERSION: i64 = 1;
const TABLES: [&str; 6] = [
    "tasks",
    "task_links",
    "task_comments",
    "task_events",
    "task_runs",
    "task_attachments",
];
pub trait ArchiveCodec {
    fn compress(&mut self, tar: &mut File, gzip: &mut File) -> Result<(), String>;
    fn decompress(&mut self, gzip: &mut File, tar: &mut dyn Write) -> Result<(), String>;
}
pub struct BoardTransfer<'a, 'b> {
    pub boards: &'a Boards<'b>,
    pub codec: &'a mut dyn ArchiveCodec,
}
fn err(e: impl ToString) -> String {
    e.to_string()
}
fn now() -> i64 {
    now_epoch() as i64
}
struct Stage(PathBuf);
impl Stage {
    fn new(parent: &Path) -> Result<Self, String> {
        fs::create_dir_all(parent).map_err(err)?;
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        for i in 0..128 {
            let path = parent.join(format!(
                ".transfer-{}-{}-{i}",
                std::process::id(),
                now_epoch().to_bits()
            ));
            match builder.create(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(err(e)),
            }
        }
        Err("unable to reserve staging directory".into())
    }
}
impl Drop for Stage {
    fn drop(&mut self) {
        if !self.0.as_os_str().is_empty() {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}
fn safe_path(s: &str) -> Result<PathBuf, String> {
    if s.starts_with(['/', '\\']) || s.contains([':', '\0']) {
        return Err("unsafe archive path".into());
    }
    let mut path = PathBuf::new();
    for part in s.split(['/', '\\']) {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." || part.ends_with(['.', ' ']) {
            return Err("unsafe archive component".into());
        }
        path.push(part);
    }
    if path.as_os_str().is_empty() {
        return Err("empty archive path".into());
    }
    Ok(path)
}
fn write_header(out: &mut File, name: &str, size: u64, kind: u8) -> Result<(), String> {
    if size > 0o77777777777 {
        return Err("entry too large for tar".into());
    }
    if name.len() > 100 {
        write_header(out, "././@LongLink", name.len() as u64 + 1, b'L')?;
        out.write_all(name.as_bytes()).map_err(err)?;
        out.write_all(&[0]).map_err(err)?;
        pad(out, name.len() as u64 + 1)?;
    }
    let mut h = [0u8; 512];
    let len = name.len().min(100);
    h[..len].copy_from_slice(&name.as_bytes()[..len]);
    h[100..108].copy_from_slice(b"0000600\0");
    h[108..116].copy_from_slice(b"0000000\0");
    h[116..124].copy_from_slice(b"0000000\0");
    h[124..135].copy_from_slice(format!("{size:011o}").as_bytes());
    h[136..147].copy_from_slice(format!("{:011o}", now()).as_bytes());
    h[148..156].fill(b' ');
    h[156] = kind;
    h[257..265].copy_from_slice(b"ustar\x0000");
    let checksum: u32 = h.iter().map(|&b| b as u32).sum();
    h[148..155].copy_from_slice(format!("{checksum:06o}\0").as_bytes());
    out.write_all(&h).map_err(err)
}
fn pad(out: &mut File, n: u64) -> Result<(), String> {
    out.write_all(&[0; 512][..((512 - n % 512) % 512) as usize])
        .map_err(err)
}
fn add_file(out: &mut File, name: &str, path: &Path) -> Result<(), String> {
    safe_path(name)?;
    let mut src = File::open(path).map_err(err)?;
    let size = src.metadata().map_err(err)?.len();
    write_header(out, name, size, b'0')?;
    if std::io::copy(&mut Read::take(&mut src, size), out).map_err(err)? != size {
        return Err("source changed while reading".into());
    }
    pad(out, size)
}
fn add_tree(out: &mut File, name: &str, dir: &Path) -> Result<usize, String> {
    if !dir.is_dir() || dir.is_symlink() {
        return Ok(0);
    }
    let mut count = 0;
    for entry in fs::read_dir(dir).map_err(err)? {
        let entry = entry.map_err(err)?;
        let kind = entry.file_type().map_err(err)?;
        let file = entry
            .file_name()
            .into_string()
            .map_err(|_| "non-UTF8 filename")?;
        let sub = format!("{name}/{file}");
        if kind.is_dir() {
            count += add_tree(out, &sub, &entry.path())?;
        } else if kind.is_file() {
            add_file(out, &sub, &entry.path())?;
            count += 1;
        }
    }
    Ok(count)
}
fn field(bytes: &[u8]) -> Result<&str, String> {
    std::str::from_utf8(bytes.split(|b| *b == 0).next().unwrap_or_default()).map_err(err)
}
fn octal(bytes: &[u8]) -> Result<u64, String> {
    u64::from_str_radix(field(bytes)?.trim(), 8).map_err(err)
}
fn unpack(tar: &mut File, dir: &Path) -> Result<PathBuf, String> {
    let mut root = None;
    let mut long: Option<String> = None;
    for _ in 0..100_000 {
        let mut h = [0; 512];
        tar.read_exact(&mut h).map_err(err)?;
        if h == [0; 512] {
            if long.is_some() {
                return Err("invalid long name".into());
            }
            return root.ok_or_else(|| "archive has no board".into());
        }
        let sum = octal(&h[148..156])?;
        h[148..156].fill(b' ');
        if h.iter().map(|&b| b as u64).sum::<u64>() != sum {
            return Err("invalid tar checksum".into());
        }
        let size = octal(&h[124..136])?;
        if size > 8 * 1024 * 1024 * 1024 {
            return Err("entry too large".into());
        }
        match h[156] {
            b'L' if size <= 8192 && long.is_none() => {
                let mut bytes = vec![0; size as usize];
                tar.read_exact(&mut bytes).map_err(err)?;
                long = Some(field(&bytes)?.to_owned());
            }
            0 | b'0' | b'5' => {
                let name = if let Some(s) = long.take() {
                    s
                } else {
                    let base = field(&h[..100])?;
                    let prefix = if &h[257..263] == b"ustar\0" {
                        field(&h[345..500])?
                    } else {
                        ""
                    };
                    if prefix.is_empty() {
                        base.to_owned()
                    } else {
                        format!("{prefix}/{base}")
                    }
                };
                let rel = safe_path(&name)?;
                let parent = dir.join(rel.iter().next().ok_or("missing root")?);
                if root.as_ref().is_some_and(|p| p != &parent) {
                    return Err("multiple archive roots".into());
                }
                root = Some(parent.clone());
                let path = dir.join(rel);
                if h[156] == b'5' {
                    if size != 0 {
                        return Err("invalid directory entry".into());
                    }
                    fs::create_dir_all(path).map_err(err)?;
                } else {
                    if path == parent {
                        return Err("board must be a directory".into());
                    }
                    fs::create_dir_all(path.parent().ok_or("invalid file")?).map_err(err)?;
                    let mut dst = OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(path)
                        .map_err(err)?;
                    if std::io::copy(&mut Read::take(&mut *tar, size), &mut dst).map_err(err)?
                        != size
                    {
                        return Err("truncated archive".into());
                    }
                }
            }
            _ => return Err("unsupported archive member; links are refused".into()),
        }
        let mut padding = [0; 512];
        tar.read_exact(&mut padding[..((512 - size % 512) % 512) as usize])
            .map_err(err)?;
    }
    Err("too many archive entries".into())
}
struct Limited<'a>(&'a mut File, u64);
impl Write for Limited<'_> {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        if data.len() as u64 > self.1 {
            return Err(std::io::Error::other("archive too large"));
        }
        let n = self.0.write(data)?;
        self.1 -= n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.0.flush()
    }
}

fn scrub(db: &Connection) -> rusqlite::Result<()> {
    check_write(db)?;
    db.execute_batch("DELETE FROM kanban_notify_subs;
        UPDATE tasks SET claim_lock=NULL,claim_expires=NULL,worker_pid=NULL,worker_started_at=NULL,current_run_id=NULL,
        last_heartbeat_at=NULL,session_id=NULL,project_id=NULL,consecutive_failures=0,last_failure_error=NULL;
        UPDATE tasks SET status='ready' WHERE status='running';
        UPDATE task_runs SET status='released',outcome=coalesce(outcome,'reclaimed'),ended_at=coalesce(ended_at,unixepoch()),last_heartbeat_at=NULL WHERE status='running';
        UPDATE task_runs SET claim_lock=NULL,worker_pid=NULL,worker_started_at=NULL,claim_expires=NULL;")
}
fn counts(db: &Connection) -> rusqlite::Result<Value> {
    let mut v = json!({});
    for table in TABLES {
        let n: i64 = db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))?;
        v[table] = json!(n);
    }
    Ok(v)
}
fn write_json(p: &Path, v: &Value) -> Result<(), String> {
    fs::write(p, serde_json::to_string_pretty(v).map_err(err)? + "\n").map_err(err)
}
fn read_json(p: &Path) -> Result<Value, String> {
    if p.metadata().map_err(err)?.len() > 1024 * 1024 {
        return Err("oversized board metadata".into());
    }
    let s = fs::read_to_string(p).map_err(err)?;
    serde_json::from_str(s.trim_start_matches('\u{feff}')).map_err(err)
}
fn snapshot(source: &Path, target: &Path) -> rusqlite::Result<Value> {
    let src = Connection::open_with_flags(source, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut db = Connection::open(target)?;
    check_write(&db)?;
    rusqlite::backup::Backup::new(&src, &mut db)?.run_to_completion(
        128,
        Duration::from_millis(10),
        None,
    )?;
    db.execute_batch(
        "PRAGMA trusted_schema=OFF;PRAGMA secure_delete=ON;PRAGMA journal_mode=DELETE;",
    )?;
    let tx = db.transaction()?;
    scrub(&tx)?;
    tx.commit()?;
    db.execute_batch("VACUUM")?;
    counts(&db)
}
fn columns(db: &Connection, table: &str) -> rusqlite::Result<Vec<String>> {
    let mut st = db.prepare(&format!("PRAGMA table_info({table})"))?;
    let rows = st.query_map([], |r| r.get(1))?;
    rows.collect()
}
/// Only copy data columns into tables built from the local schema. Do not run
/// migrations on untrusted schemas or attach their triggers to the board.
fn copy_rows(src: &Connection, dst: &Connection) -> rusqlite::Result<()> {
    check_write(dst)?;
    for t in TABLES {
        let table:bool=src.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name=? AND type='table' AND upper(sql) LIKE 'CREATE TABLE%')",[t],|r|r.get(0))?;
        if !table {
            if t == "tasks" {
                return Err(rusqlite::Error::InvalidQuery);
            }
            continue;
        }
        let shipped = columns(src, t)?;
        let fields = columns(dst, t)?
            .into_iter()
            .filter(|c| shipped.contains(c))
            .collect::<Vec<_>>();
        if fields.is_empty() {
            return Err(rusqlite::Error::InvalidQuery);
        }
        let names = fields.join(",");
        let params = vec!["?"; fields.len()].join(",");
        let mut read = src.prepare(&format!("SELECT {names} FROM {t}"))?;
        let mut rows = read.query([])?;
        let mut insert = dst.prepare(&format!("INSERT INTO {t}({names}) VALUES({params})"))?;
        while let Some(row) = rows.next()? {
            let values = (0..fields.len())
                .map(|i| row.get::<_, rusqlite::types::Value>(i))
                .collect::<rusqlite::Result<Vec<_>>>()?;
            insert.execute(rusqlite::params_from_iter(values))?;
        }
    }
    Ok(())
}
fn populate(
    source: &Path,
    dest: &Path,
    slug: &str,
) -> Result<(Value, usize, usize, Vec<String>), String> {
    let src = Connection::open_with_flags(source, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(err)?;
    src.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA query_only=ON")
        .map_err(err)?;
    let mut db = Connection::open(dest.join("kanban.db")).map_err(err)?;
    check_write(&db).map_err(err)?;
    init_db(&mut db).map_err(err)?;
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(err)?;
    copy_rows(&src, &tx).map_err(err)?;
    scrub(&tx).map_err(err)?;
    let mut restored = 0;
    let mut dropped = 0;
    let mut warnings = vec![];
    let mut st = tx
        .prepare("SELECT id,task_id,stored_path FROM task_attachments")
        .map_err(err)?;
    let rows = st
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })
        .map_err(err)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(err)?;
    drop(st);
    for (id, task, old) in rows {
        let name = old.rsplit(['/', '\\']).next().unwrap_or_default();
        let safe = |s: &str| {
            safe_path(s).is_ok_and(|p| p.components().count() == 1 && !s.contains(['/', '\\']))
        };
        let file = dest.join("attachments").join(&task).join(name);
        if safe(&task) && safe(name) && file.is_file() && !file.is_symlink() {
            tx.execute(
                "UPDATE task_attachments SET stored_path=? WHERE id=?",
                params![file.to_string_lossy(), id],
            )
            .map_err(err)?;
            restored += 1;
        } else {
            tx.execute("DELETE FROM task_attachments WHERE id=?", [id])
                .map_err(err)?;
            dropped += 1;
        }
    }
    if dropped > 0 {
        warnings.push(format!(
            "{dropped} attachment record(s) dropped — the files were not in the archive"
        ));
    }
    let mut stmt=tx.prepare("SELECT id FROM tasks WHERE workspace_kind IN ('dir','worktree') AND status IN ('ready','running','todo','scheduled')").map_err(err)?;
    let parked = stmt
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(err)?
        .collect::<rusqlite::Result<HashSet<_>>>()
        .map_err(err)?;
    drop(stmt);
    tx.execute_batch("UPDATE tasks SET workspace_path=NULL,branch_name=NULL;
        UPDATE tasks SET status='triage' WHERE workspace_kind IN ('dir','worktree') AND status IN ('ready','running','todo','scheduled');").map_err(err)?;
    if !parked.is_empty() {
        warnings.push(format!(
            "{} task(s) moved to triage — their workspace needs a local path",
            parked.len()
        ));
    }
    let mut st = tx.prepare("SELECT id FROM tasks").map_err(err)?;
    let ids = st
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(err)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(err)?;
    drop(st);
    for id in ids {
        let payload = json!({"board":slug,"parked":parked.contains(&id)});
        tx.execute(
            "INSERT INTO task_events(task_id,kind,payload,created_at) VALUES(?,'imported',?,?)",
            params![id, payload.to_string(), now()],
        )
        .map_err(err)?;
    }
    tx.commit().map_err(err)?;
    Ok((counts(&db).map_err(err)?, restored, parked.len(), warnings))
}
fn reserve(boards: &Boards<'_>, preferred: &str) -> Result<(String, Stage), String> {
    let stem = preferred[..preferred.len().min(58)].trim_end_matches(['-', '_']);
    for i in 1..100_000 {
        let slug = if i == 1 {
            if preferred == DEFAULT_BOARD {
                continue;
            }
            preferred.to_owned()
        } else {
            format!("{stem}-{i}")
        };
        let dir = boards.boards_root().join(&slug);
        match fs::create_dir(&dir) {
            Ok(()) => return Ok((slug, Stage(dir))),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(err(e)),
        }
    }
    Err("no available board slug".into())
}
fn expand(path: &str) -> PathBuf {
    if let Some(rest) = path.strip_prefix("~/") {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home).join(rest);
        }
    }
    PathBuf::from(path)
}
impl Transfer for BoardTransfer<'_, '_> {
    fn export_board(
        &mut self,
        board: &str,
        output: &str,
        attachments: bool,
        logs: bool,
    ) -> Result<Value, String> {
        let b = self.boards;
        b.check_mutation()?;
        let slug = if board.trim().is_empty() {
            b.get_current_board()
        } else {
            normalize_board_slug(board)?
        };
        if !b.board_exists(&slug) {
            return Err(format!("board '{slug}' does not exist"));
        }
        let db = b.kanban_db_path(&slug)?;
        if !db.is_file() || db.is_symlink() {
            return Err("board database unavailable".into());
        }
        let base = output
            .strip_suffix(".tar.gz")
            .or_else(|| output.strip_suffix(".tgz"))
            .unwrap_or(output);
        let archive = expand(&format!("{base}.tar.gz"));
        let parent = archive
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let stage = Stage::new(parent)?;
        let root = &stage.0;
        let board_root = if slug == DEFAULT_BOARD {
            b.home.join("kanban")
        } else {
            b.board_dir(&slug)?
        };
        let stage_path = root.canonicalize().map_err(err)?;
        for (leaf, include) in [("attachments", attachments), ("logs", logs)] {
            let source = board_root.join(leaf);
            if include
                && source.try_exists().map_err(err)?
                && stage_path.starts_with(source.canonicalize().map_err(err)?)
            {
                return Err("output directory overlaps board export source".into());
            }
        }
        let mut counts = snapshot(&db, &root.join("kanban.db")).map_err(err)?;
        let mut meta = b.read_board_metadata(&slug)?;
        if let Some(o) = meta.as_object_mut() {
            o.remove("db_path");
        }
        for k in ["default_workdir", "project_id", "project_profile"] {
            meta[k] = Value::Null;
        }
        write_json(&root.join("board.json"), &meta)?;
        let mut tar = File::create(root.join("board.tar")).map_err(err)?;
        for (leaf, include, key) in [
            ("attachments", attachments, "attachment_files"),
            ("logs", logs, "log_files"),
        ] {
            let n = if include {
                add_tree(&mut tar, &format!("{slug}/{leaf}"), &board_root.join(leaf))?
            } else {
                0
            };
            counts[key] = json!(n);
        }
        let manifest = json!({"format":ARCHIVE_FORMAT,"format_version":ARCHIVE_FORMAT_VERSION,"board":slug,
            "board_name":meta["name"],"exported_at":now(),"hermes_version":env!("CARGO_PKG_VERSION"),
            "includes":{"attachments":attachments,"logs":logs},"counts":counts});
        write_json(&root.join("manifest.json"), &manifest)?;
        for file in ["manifest.json", "board.json", "kanban.db"] {
            add_file(&mut tar, &format!("{slug}/{file}"), &root.join(file))?;
        }
        tar.write_all(&[0u8; 1024]).map_err(err)?;
        drop(tar);
        let target = root.join("board.gz");
        let mut gzip = File::create(&target).map_err(err)?;
        self.codec.compress(
            &mut File::open(root.join("board.tar")).map_err(err)?,
            &mut gzip,
        )?;
        gzip.sync_all().map_err(err)?;
        let size = gzip.metadata().map_err(err)?.len();
        drop(gzip);
        if size == 0 {
            return Err("empty archive".into());
        }
        fs::rename(target, &archive).map_err(err)?;
        Ok(json!({"board":slug,"archive":archive.to_string_lossy(),"size":size,"counts":counts}))
    }
    fn import_board(
        &mut self,
        archive: &str,
        as_slug: Option<&str>,
        activate: bool,
    ) -> Result<Value, String> {
        let b = self.boards;
        b.check_mutation()?;
        if std::env::var_os("AMATERAS_KANBAN_DB").is_some_and(|s| !s.is_empty()) {
            return Err("cannot import while the database is pinned".into());
        }
        let stage = Stage::new(&b.boards_root())?;
        let tar_path = stage.0.join("board.tar");
        let mut tar = File::create(&tar_path).map_err(err)?;
        self.codec.decompress(
            &mut File::open(expand(archive)).map_err(err)?,
            &mut Limited(&mut tar, 8 * 1024 * 1024 * 1024),
        )?;
        drop(tar);
        let root = unpack(
            &mut File::open(&tar_path).map_err(err)?,
            &stage.0.join("contents"),
        )?;
        let m = read_json(&root.join("manifest.json"))?;
        if m["format"] != ARCHIVE_FORMAT
            || m["format_version"].as_i64() != Some(ARCHIVE_FORMAT_VERSION)
        {
            return Err("unsupported kanban archive format or version".into());
        }
        if !root.join("kanban.db").is_file() {
            return Err("archive is missing kanban.db".into());
        }
        let requested = normalize_board_slug(
            as_slug
                .filter(|s| !s.is_empty())
                .or_else(|| m["board"].as_str().filter(|s| !s.is_empty()))
                .or_else(|| root.file_name()?.to_str())
                .ok_or("missing board slug")?,
        )?;
        let meta = read_json(&root.join("board.json")).unwrap_or_default();
        let (slug, mut landing) = reserve(b, &requested)?;
        let target = &landing.0;
        let db_path = b.kanban_db_path(&slug)?;
        if db_path != target.join("kanban.db") {
            return Err("database pin conflicts with board directory".into());
        }
        for folder in ["attachments", "logs"] {
            let src = root.join(folder);
            if src.is_dir() {
                fs::rename(src, target.join(folder)).map_err(err)?;
            }
        }
        let snapshot = stage.0.join("source.db");
        fs::rename(root.join("kanban.db"), &snapshot).map_err(err)?;
        let (counts, restored, parked, warnings) = populate(&snapshot, target, &slug)?;
        let name = meta["name"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| m["board_name"].as_str().filter(|s| !s.is_empty()))
            .unwrap_or(&slug);
        b.write_board_metadata(&slug,&json!({"name":name,"description":meta["description"],"icon":meta["icon"],"color":meta["color"],"archived":false}))?;
        let result = json!({"board":slug,"requested_board":requested,"renamed":slug!=requested,"name":name,
            "path":target.to_string_lossy(),"db_path":db_path.to_string_lossy(),
            "source":{"board":m["board"],"exported_at":m["exported_at"],"hermes_version":m["hermes_version"]},
            "counts":counts,"attachments_restored":restored,"tasks_parked":parked,"warnings":warnings,"activated":activate});
        landing.0.clear();
        if activate {
            b.set_current_board(&slug)?;
        }
        Ok(result)
    }
}
crate::native::inputs::fields! {
    @module runtime_inputs;
    Manifest {
        board,
        board_name,
        exported_at,
        format,
        format_version,
    }
    Meta {
        name,
    }
    StagedMeta {
        color || "",
        description || "",
        icon || "",
        name,
    }
}

crate::native::inputs::required! {
    Row {
        id,
        stored_path,
        task_id,
    }
}

crate::native::inputs::edits! {
    Meta {
        pop_db_path remove ["db_path"] => null,
    }
}

crate::native::inputs::assign! {
    Meta {
        set_default_workdir ["default_workdir"] => null,
        set_project_id ["project_id"] => null,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn traversal() {
        for name in ["../a", "/a", "d/C:foo", "a\\..\\b", "../.", "a/.. "] {
            assert!(safe_path(name).is_err());
        }
        assert!(safe_path("b/attachments/t/file.md").is_ok());
    }
    #[test]
    fn scrub_runtime() -> rusqlite::Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(super::super::kanban_db::SCHEMA_SQL)?;
        db.execute_batch("INSERT INTO tasks(id,title,status,created_at,session_id) VALUES('t','task','running',1,'private');
            INSERT INTO kanban_notify_subs(task_id,platform,chat_id,created_at) VALUES('t','slack','private',1);")?;
        scrub(&db)?;
        assert!(db.query_row("SELECT status='ready' AND session_id IS NULL AND NOT EXISTS(SELECT 1 FROM kanban_notify_subs) FROM tasks",[],|r|r.get::<_,bool>(0))?);
        Ok(())
    }
}
