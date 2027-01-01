use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new(
        "GET",
        "/api/ops/backup/chunk",
        "read_dashboard_backup_chunk",
    )
    .router("transfer")
    .params(&[
        Param::new("archive", Kind::Str, true),
        Param::new("offset", Kind::Int, false)
            .fallback("0")
            .range(0, i64::MAX),
        Param::new("length", Kind::Int, false)
            .fallback("8388608")
            .range(1, 8 * 1024 * 1024),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new("POST", "/api/ops/transfer/chunk", "append_transfer_chunk")
        .router("transfer")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/ops/transfer/restore", "restore_transfer")
        .router("transfer")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/ops/transfer/pack", "pack_transfer_profiles")
        .router("transfer")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "POST",
        "/api/ops/transfer/pack/discard",
        "discard_transfer_pack",
    )
    .router("transfer")
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/ops/transfer/profiles", "list_receivable_names")
        .router("transfer")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "POST",
        "/api/ops/transfer/profiles",
        "receive_transfer_profiles",
    )
    .router("transfer")
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "GET",
        "/api/ops/transfer/profiles/status",
        "transfer_profiles_status",
    )
    .router("transfer")
    .params(&[
        Param::new("action_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "POST",
        "/api/ops/transfer/profiles/undo",
        "undo_transfer_profiles",
    )
    .router("transfer")
    .params(&[Param::new("profile", Kind::Str, false)]),
];

crate::native::inputs::fields! {
    Body {
        action_id || "",
        archive || "",
        data || "",
        offset,
        profiles,
        size,
        upload_id || "",
    }
}

pub const CHUNK_MAX: usize = 8 * 1024 * 1024;
pub const UPLOAD_STALE_SECONDS: usize = 3600;

crate::native::inputs::fields! {
    @module option_inputs;
    Body {
        request_key,
    }
    Item {
        archive_root,
        name,
    }
    Result {
        created || [],
        undone || [],
    }
}
use crate::{
    gateway::hosted_room_attachments::{decode_content_base64, encode_content_base64},
    hermes_cli::{
        import_record::{protected_destination, Journal},
        profile_transfer::valid_name,
        profile_transfer_receive::{self, Received},
        profiles_run_elsewhere::profile_id,
        web_deps::{Host, Invocation},
        web_server_sessions::Response as Reply,
    },
};
use serde_json::{json, Value};
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};
pub const TRANSFER_MAX_BYTES: u64 = 32 << 30;
pub const BODY_MAX: usize = CHUNK_MAX * 4 / 3 + 4096;
const UPLOAD: &str = "transfer-upload-";
const PACK: &str = "transfer-profiles-";
static FILES: Mutex<()> = Mutex::new(());
fn random<const N: usize>() -> Result<String, u16> {
    let mut bytes = [0; N];
    File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .map_err(|_| 503u16)?;
    use std::fmt::Write as _;
    let mut hex = String::with_capacity(N * 2);
    for b in bytes {
        write!(&mut hex, "{b:02x}").map_err(|_| 503u16)?;
    }
    Ok(hex)
}
pub fn upload_name(id: &str) -> Result<String, u16> {
    if id.len() != 24
        || !id
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    {
        return Err(404);
    }
    Ok(format!("{UPLOAD}{id}.zip"))
}
pub fn decode_chunk(raw: &str) -> Result<Vec<u8>, u16> {
    if raw.is_empty() {
        return Ok(vec![]);
    }
    if raw.len() > CHUNK_MAX.div_ceil(3) * 4 {
        return Err(413);
    }
    let data = decode_content_base64(raw).map_err(|_| 400u16)?;
    if data.len() > CHUNK_MAX {
        return Err(413);
    }
    Ok(data)
}
pub fn checked_end(received: u64, offset: u64, length: usize) -> Result<u64, u16> {
    if offset > received {
        return Err(409);
    }
    if length > CHUNK_MAX
        || offset
            .checked_add(length as u64)
            .is_none_or(|n| n > TRANSFER_MAX_BYTES)
    {
        return Err(413);
    }
    Ok(received.max(offset + length as u64))
}
fn private_file(path: &Path) -> Result<File, u16> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create_new(true);
    #[cfg(unix)]
    options.mode(0o600);
    options.open(path).map_err(|_| 503)
}
fn regular(path: &Path) -> Result<fs::Metadata, u16> {
    let m = path.symlink_metadata().map_err(|_| 404u16)?;
    if !m.is_file() {
        return Err(404);
    }
    #[cfg(unix)]
    if m.nlink() != 1 {
        return Err(403);
    }
    Ok(m)
}
fn open_existing(path: &Path, write: bool) -> Result<File, u16> {
    let before = regular(path)?;
    let file = OpenOptions::new()
        .read(true)
        .write(write)
        .open(path)
        .map_err(|_| 503u16)?;
    let after = file.metadata().map_err(|_| 503u16)?;
    if !after.is_file() || before.len() != after.len() {
        return Err(409);
    }
    #[cfg(unix)]
    if (before.dev(), before.ino(), 1) != (after.dev(), after.ino(), after.nlink()) {
        return Err(409);
    }
    Ok(file)
}
#[derive(Clone)]
pub struct Backups {
    root: PathBuf,
}
impl Backups {
    pub fn new(root: &Path) -> Result<Self, u16> {
        if !root.is_absolute() {
            return Err(400);
        }
        let mut dir = fs::DirBuilder::new();
        dir.recursive(true);
        #[cfg(unix)]
        dir.mode(0o700);
        dir.create(root).map_err(|_| 503u16)?;
        if !root.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            return Err(403);
        }
        Ok(Self {
            root: root.canonicalize().map_err(|_| 503u16)?,
        })
    }
    fn upload(&self, id: &str) -> Result<PathBuf, u16> {
        Ok(self.root.join(upload_name(id)?))
    }
    fn archive(&self, name: &str) -> Result<PathBuf, u16> {
        let input = Path::new(name);
        if input
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
            || name.contains(['\\', '\0'])
        {
            return Err(403);
        }
        let file = input.file_name().and_then(|s| s.to_str()).ok_or(404u16)?;
        let path = self.root.join(file);
        if input != Path::new(file) && input != path
            || protected_destination(&path)
            || file.starts_with('.')
            || file.to_ascii_lowercase().starts_with(UPLOAD)
            || !matches!(
                path.extension().and_then(|s| s.to_str()),
                Some("zip" | "tar" | "gz")
            )
        {
            return Err(403);
        }
        regular(&path)?;
        Ok(path)
    }
    pub fn read_chunk(&self, name: &str, offset: u64, length: usize) -> Reply {
        if !(1..=CHUNK_MAX).contains(&length) {
            return Err(400);
        }
        let mut file = open_existing(&self.archive(name)?, false)?;
        let size = file.metadata().map_err(|_| 503u16)?.len();
        let mut bytes = vec![0; size.saturating_sub(offset).min(length as u64) as usize];
        if !bytes.is_empty() {
            file.seek(SeekFrom::Start(offset))
                .and_then(|_| file.read_exact(&mut bytes))
                .map_err(|_| 503u16)?;
        }
        Ok(
            json!({"data":encode_content_base64(&bytes),"offset":offset,"size":size,"done":offset.saturating_add(bytes.len()as u64)>=size}),
        )
    }
    pub fn append(&self, id: &str, offset: u64, data: &[u8]) -> Reply {
        let create = id.is_empty();
        if create && offset != 0 {
            return Err(400);
        }
        if data.len() > CHUNK_MAX {
            return Err(413);
        }
        let id = if create {
            random::<12>()?
        } else {
            id.to_owned()
        };
        let path = self.upload(&id)?;
        let _guard = FILES.lock().map_err(|_| 503u16)?;
        let mut file = if create {
            private_file(&path)?
        } else {
            open_existing(&path, true)?
        };
        let received = file.metadata().map_err(|_| 503u16)?.len();
        let end = checked_end(received, offset, data.len())?;
        let mut held = vec![0; (received - offset).min(data.len() as u64) as usize];
        file.seek(SeekFrom::Start(offset))
            .and_then(|_| file.read_exact(&mut held))
            .map_err(|_| 503u16)?;
        let rest = data.strip_prefix(held.as_slice()).ok_or(409u16)?;
        if !rest.is_empty() {
            file.write_all(rest)
                .and_then(|_| file.sync_data())
                .map_err(|_| 503u16)?;
        }
        if create {
            self.prune(&path, false, SystemTime::now())
        }
        Ok(json!({"upload_id":id,"received":end}))
    }
    fn prune(&self, current: &Path, packs: bool, now: SystemTime) {
        let Ok(files) = self.root.read_dir() else {
            return;
        };
        for f in files.flatten() {
            let path = f.path();
            let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            let matches = if packs {
                name.starts_with(PACK) && name.ends_with(".tar")
            } else {
                name.starts_with(UPLOAD) && name.ends_with(".zip")
            };
            if !matches || path == current {
                continue;
            }
            if regular(&path)
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| now.duration_since(t).ok())
                .is_some_and(|age| age.as_secs() > UPLOAD_STALE_SECONDS as u64)
            {
                let _ = fs::remove_file(path);
            }
        }
    }
    // Only run after reserving the sole import slot. A paused upload or an
    // in-flight worker is never a candidate for this cleanup.
    fn prune_restored(&self, current: &Path) {
        let Ok(files) = self.root.read_dir() else {
            return;
        };
        for item in files.flatten() {
            let path = item.path();
            let Some(id) = path
                .file_name()
                .and_then(|s| s.to_str())
                .and_then(|s| s.strip_prefix(".claimed-"))
                .and_then(|s| s.strip_suffix(".zip"))
            else {
                continue;
            };
            if path == current || id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
                continue;
            }
            if regular(&path)
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age.as_secs() > UPLOAD_STALE_SECONDS as u64)
            {
                let _ = fs::remove_file(path);
            }
        }
    }
    pub fn discard(&self, name: &str) -> Reply {
        let _guard = FILES.lock().map_err(|_| 503u16)?;
        let path = self.archive(name)?;
        if !path
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.starts_with(PACK) && s.ends_with(".tar"))
        {
            return Err(403);
        }
        fs::remove_file(path).map_err(|_| 503u16)?;
        Ok(json!({"ok":true}))
    }
}

pub fn wanted(raw: &Value) -> Result<Vec<(String, String)>, u16> {
    let rows = raw.as_array().filter(|a| !a.is_empty()).ok_or(400u16)?;
    let mut seen = BTreeSet::new();
    rows.iter()
        .map(|r| {
            let root = r["archive_root"]
                .as_str()
                .filter(|s| profile_id(s))
                .ok_or(400u16)?;
            let name = r["name"].as_str().and_then(valid_name).ok_or(400u16)?;
            if !seen.insert(name.clone()) {
                return Err(400);
            }
            Ok((root.into(), name))
        })
        .collect()
}
pub fn pack_names(raw: &Value) -> Result<Vec<String>, u16> {
    let rows = raw.as_array().filter(|a| !a.is_empty()).ok_or(400u16)?;
    let mut seen = BTreeSet::new();
    let mut names = Vec::new();
    for row in rows {
        let s = row.as_str().filter(|s| profile_id(s)).ok_or(400u16)?;
        if seen.insert(s) {
            names.push(s.to_owned())
        }
    }
    Ok(names)
}
pub fn available_names(root: &Path, hostname: &str) -> Reply {
    let mut names = BTreeSet::new();
    match root.read_dir() {
        Ok(entries) => {
            for file in entries {
                let name = file
                    .map_err(|_| 503u16)?
                    .file_name()
                    .into_string()
                    .map_err(|_| 503u16)?;
                if name != "default" && !name.starts_with('.') {
                    names.insert(name);
                }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
        Err(_) => return Err(503),
    }
    let mut all = vec!["default".to_owned()];
    all.extend(names);
    let slug =
        crate::hermes_cli::profile_transfer::slug(hostname.split('.').next().unwrap_or_default());
    Ok(json!({"names":all,"host":if slug.is_empty(){"computer"}else{&slug}}))
}
pub fn request_id(owner: &str, body: &Value) -> Result<String, u16> {
    match body["request_key"].as_str() {
        Some(key) if key.chars().count() <= super::import_ops::REQUEST_KEY_MAX => {
            super::import_ops::action_id(Some(owner), key).ok_or(400)
        }
        Some(_) => Err(400),
        None => random::<16>(),
    }
}
pub fn received_value(r: &Received) -> Value {
    json!({"created":r.created,"failed":r.failed,"messaging_off":r.messaging_off,"routines_paused":r.routines_paused})
}
#[derive(Default)]
struct Lines {
    count: u64,
    recent: VecDeque<String>,
}
#[derive(Clone)]
pub struct Transfers {
    journal: Journal,
    logs: Arc<Mutex<BTreeMap<String, Lines>>>,
}
impl Transfers {
    pub fn new(journal: Journal) -> Self {
        Self {
            journal,
            logs: Arc::default(),
        }
    }
    pub fn status(&self, id: &str) -> Reply {
        let e = self.journal.lookup(id)?;
        if e.kind.as_deref() != Some("profiles") {
            return Err(404);
        }
        let mut v = e.status(self.journal.live(&e));
        v["name"] = json!("profiles");
        v["result"] = if e.result.is_null() {
            json!({})
        } else {
            e.result
        };
        let logs = self.logs.lock().map_err(|_| 503u16)?;
        let empty = Lines::default();
        let lines = logs.get(id).unwrap_or(&empty);
        v["lines"] = json!(lines.recent);
        v["line_count"] = json!(lines.count);
        Ok(v)
    }
}
#[derive(Debug, PartialEq, Eq)]
pub enum ImportPlan {
    Restore,
    Profiles(Vec<(String, String)>),
}
impl ImportPlan {
    fn kind(&self) -> &'static str {
        match self {
            Self::Restore => "restore",
            Self::Profiles(_) => "profiles",
        }
    }
    pub fn flags(&self) -> &'static [&'static str] {
        match self {
            Self::Restore => &[
                "--force",
                "--keep-host",
                "--messaging-off",
                "--routines-paused",
            ],
            Self::Profiles(_) => &[],
        }
    }
}
/// Ownership of a claimed upload moves to the worker. Dropping the worker
/// resolves the reservation even if a queue rejects it or a task unwinds.
pub struct ImportWorker {
    runs: Transfers,
    id: String,
    plan: ImportPlan,
    path: PathBuf,
    finished: bool,
}
impl ImportWorker {
    pub fn id(&self) -> &str {
        &self.id
    }
    pub fn plan(&self) -> &ImportPlan {
        &self.plan
    }
    pub fn archive(&self) -> &Path {
        &self.path
    }
    pub fn line(&self, public: &str) -> Result<(), u16> {
        let mut logs = self.runs.logs.lock().map_err(|_| 503u16)?;
        let lines = logs.entry(self.id.clone()).or_default();
        if lines.recent.len() == 40 {
            lines.recent.pop_front();
        }
        lines.count = lines.count.saturating_add(1);
        lines.recent.push_back(public.chars().take(4096).collect());
        Ok(())
    }
    pub fn progress(&self, result: &Received) -> Result<(), u16> {
        if self.plan == ImportPlan::Restore {
            return Err(409);
        }
        self.runs.journal.update(&self.id, |e| {
            e.result = received_value(result);
            Ok(())
        })
    }
    pub fn undo_point(&self, path: &Path) -> Result<(), u16> {
        if self.plan != ImportPlan::Restore || !path.is_absolute() {
            return Err(409);
        }
        self.runs.journal.update(&self.id, |e| {
            e.undo_archive = Some(path.to_str().ok_or(400u16)?.to_owned());
            Ok(())
        })
    }
    pub fn receive(
        self,
        host: &mut impl profile_transfer_receive::ReceiveHost,
        manifest: &[u8],
    ) -> Result<(), u16> {
        let ImportPlan::Profiles(names) = &self.plan else {
            return Err(409);
        };
        let mut result = Received::default();
        let outcome = profile_transfer_receive::receive_profiles(
            host,
            manifest,
            names,
            &self.id,
            &mut result,
        );
        self.progress(&result)?;
        if outcome.is_err() {
            self.line("The transfer could not be read.")?;
            self.finish(1)?;
            return Err(400);
        }
        self.finish(0)
    }
    pub fn finish(mut self, code: i64) -> Result<(), u16> {
        self.runs.journal.finish(&self.id, code)?;
        self.finished = true;
        Ok(())
    }
}
impl Drop for ImportWorker {
    fn drop(&mut self) {
        if !self.finished {
            let _ = self.runs.journal.finish(&self.id, 1);
        }
        if self.plan != ImportPlan::Restore || !self.finished {
            let _ = fs::remove_file(&self.path);
        }
    }
}

pub struct Packed {
    pub name: String,
    pub display_name: String,
    pub sign_ins: Vec<String>,
}
pub trait TransferHost {
    fn configured(&self) -> bool;
    fn backups(&self) -> &Backups;
    fn profiles_root(&self) -> &Path;
    fn hostname(&self) -> &str;
    /// Only write a locally approved, scrubbed archive to the supplied file.
    fn pack(&self, _names: &[String], _file: &mut File) -> Result<Vec<Packed>, u16> {
        Err(403)
    }
    /// Use the host ZIP reader and its normal backup validation before import.
    fn valid_zip(&self, _archive: &Path) -> Result<bool, u16> {
        Err(403)
    }
    fn enqueue(&self, worker: ImportWorker) -> Result<(), u16>;
    /// Recheck marker and filesystem identity under the profile deletion lock.
    fn remove_owned(&self, _id: &str, _entry: &Value) -> Result<(), u16> {
        Err(403)
    }
}
struct Cleanup(PathBuf);
impl Drop for Cleanup {
    fn drop(&mut self) {
        if !self.0.as_os_str().is_empty() {
            let _ = fs::remove_file(&self.0);
        }
    }
}
fn pack(host: &dyn TransferHost, body: &Value) -> Reply {
    let names = pack_names(&body["profiles"])?;
    let store = host.backups();
    let now = SystemTime::now();
    let stamp = now
        .duration_since(UNIX_EPOCH)
        .map_err(|_| 503u16)?
        .as_secs();
    let token = random::<12>()?;
    let path = store.root.join(format!("{PACK}{stamp}-{token}.tar"));
    let tmp = store.root.join(format!(".pack-{token}"));
    let mut file = private_file(&tmp)?;
    let mut guard = Cleanup(tmp);
    let packed = host.pack(&names, &mut file)?;
    if packed.len() != names.len() || packed.iter().zip(&names).any(|(p, n)| p.name != *n) {
        return Err(409);
    }
    file.sync_all().map_err(|_| 503u16)?;
    let size = file.metadata().map_err(|_| 503u16)?.len();
    if size == 0 {
        return Err(400);
    }
    if size > TRANSFER_MAX_BYTES {
        return Err(413);
    }
    let profiles = packed
        .into_iter()
        .map(|p| json!({"name":p.name,"display_name":p.display_name,"sign_ins":p.sign_ins}))
        .collect::<Vec<_>>();
    let _guard = FILES.lock().map_err(|_| 503u16)?;
    fs::rename(&guard.0, &path).map_err(|_| 503u16)?;
    guard.0.clear();
    store.prune(&path, true, now);
    Ok(json!({"archive":path,"size":size,"profiles":profiles}))
}

impl Transfers {
    fn start(&self, host: &dyn TransferHost, owner: &str, body: &Value, plan: ImportPlan) -> Reply {
        let store = host.backups();
        let upload = store.upload(body["upload_id"].as_str().unwrap_or(""))?;
        let restoring = plan == ImportPlan::Restore;
        let id = request_id(if restoring { owner } else { "default" }, body)?;
        let path = store.root.join(format!(".claimed-{id}.zip"));
        let mut reply =
            json!({"ok":true,"name":if restoring{"import"}else{"profiles"},"action_id":id});
        if restoring {
            reply["archive"] = json!(path);
            reply["keep_host"] = json!(true);
            reply["pid"] = json!(std::process::id());
        }
        {
            let _guard = FILES.lock().map_err(|_| 503u16)?;
            let mut moved = false;
            let reservation = self.journal.reserve(&id, plan.kind(), path.to_str(), || {
                let size = regular(&upload)?.len();
                if size > TRANSFER_MAX_BYTES {
                    return Err(413);
                }
                if Some(size) != body["size"].as_u64() {
                    return Err(409);
                }
                if path.symlink_metadata().is_ok() {
                    return Err(409);
                }
                fs::rename(&upload, &path).map_err(|_| 503u16)?;
                moved = true;
                Ok(())
            });
            match reservation {
                Err(code) => {
                    if moved {
                        let _ = fs::rename(&path, &upload);
                    }
                    return Err(code);
                }
                Ok(false) => {
                    let prior = self.journal.lookup(&id)?;
                    if prior.source.as_deref() != path.to_str() {
                        return Err(409);
                    }
                    if let Some(status) = prior.result["admission_error"]
                        .as_u64()
                        .and_then(|s| u16::try_from(s).ok())
                        .filter(|s| (400..600).contains(s))
                    {
                        return Err(status);
                    }
                    if restoring {
                        reply["pid"] = json!(prior.pid)
                    } else if regular(&upload).is_ok() {
                        fs::remove_file(&upload).map_err(|_| 503u16)?;
                    }
                    reply["replayed"] = json!(true);
                    return Ok(reply);
                }
                Ok(true) => {
                    store.prune(&path, false, SystemTime::now());
                    store.prune_restored(&path);
                }
            }
        }
        let worker = ImportWorker {
            runs: self.clone(),
            id: id.clone(),
            plan,
            path,
            finished: false,
        };
        let enqueue = || {
            if restoring && !host.valid_zip(worker.archive())? {
                return Err(400);
            }
            host.enqueue(worker)
        };
        if let Err(status) = enqueue() {
            // A refused dispatch is not a successful idempotent replay.
            self.journal.update(&id, |entry| {
                entry.result["admission_error"] = json!(status);
                Ok(())
            })?;
            return Err(status);
        }
        Ok(reply)
    }
    fn undo(&self, host: &dyn TransferHost, id: &str) -> Reply {
        let undo = random::<16>()?;
        if !self.journal.reserve(&undo, "profiles-undo", None, || {
            let row = self.journal.lookup(id)?;
            if row.kind.as_deref() != Some("profiles") {
                return Err(404);
            }
            Ok(())
        })? {
            return Err(409);
        }
        let result = self.remove_created(host, id);
        self.journal.finish(&undo, i64::from(result.is_err()))?;
        result
    }
    fn remove_created(&self, host: &dyn TransferHost, id: &str) -> Reply {
        let row = self.journal.lookup(id)?;
        let mut removed = row.result["undone"].as_array().cloned().unwrap_or_default();
        let mut failed = vec![];
        let mut lines = vec![];
        let root = host.profiles_root();
        if root.symlink_metadata().is_ok_and(|m| !m.is_dir()) {
            return Err(403);
        }
        for entry in row.result["created"].as_array().into_iter().flatten() {
            if removed.contains(&entry["name"]) {
                continue;
            }
            let Some(name) = entry["name"]
                .as_str()
                .filter(|s| valid_name(s).as_deref() == Some(*s))
            else {
                return Err(409);
            };
            let dir = root.join(name);
            let missing = || {
                dir.symlink_metadata()
                    .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
            };
            if missing()
                || profile_transfer_receive::created_by(&dir, id, entry)
                    && (host.remove_owned(id, entry).is_ok() || missing())
            {
                removed.push(json!(name));
                self.journal.update(id, |e| {
                    e.result["undone"] = json!(removed);
                    Ok(())
                })?;
                lines.push(format!("Removed {name}"));
            } else {
                failed.push(
                    json!({"name":name,"error":"Profile ownership changed or removal was refused"}),
                );
                lines.push(format!("Kept {name}"));
            }
        }
        Ok(json!({"ok":failed.is_empty(),"removed":removed,"failed":failed,"lines":lines}))
    }
}
pub struct TransferRoutes<'a> {
    pub profiles: BTreeMap<String, &'a dyn TransferHost>,
    pub default_profile: &'a str,
    pub runs: &'a Transfers,
    pub writable: bool,
}
impl Host for TransferRoutes<'_> {
    fn authorize(&self, call: &Invocation<'_>) -> bool {
        let route = call.request.route;
        route.router == "transfer"
            && call.principal.is_some_and(|p| {
                p.local_owner
                    && (p.profile.is_none()
                        || matches!(
                            route.operation,
                            "read_dashboard_backup_chunk"
                                | "append_transfer_chunk"
                                | "restore_transfer"
                        ))
            })
            && super::_common::settings_owner(call, self.default_profile).is_ok()
            && match route.method {
                "GET" => matches!(
                    route.operation,
                    "read_dashboard_backup_chunk"
                        | "list_receivable_names"
                        | "transfer_profiles_status"
                ),
                "POST" => {
                    self.writable
                        && matches!(
                            route.operation,
                            "append_transfer_chunk"
                                | "restore_transfer"
                                | "pack_transfer_profiles"
                                | "discard_transfer_pack"
                                | "receive_transfer_profiles"
                                | "undo_transfer_profiles"
                        )
                }
                _ => false,
            }
    }
    fn invoke(&self, call: Invocation<'_>) -> Reply {
        if !self.authorize(&call) {
            return Err(403);
        }
        let args = call.arguments()?;
        let owner = super::_common::settings_owner(&call, self.default_profile)?;
        let p = *self.profiles.get(owner).ok_or(404u16)?;
        let op = call.request.route.operation;
        if call.request.route.method == "POST"
            && self.profiles.len() > 1
            && args["profile"].as_str().is_none_or(str::is_empty)
        {
            return Err(400);
        }
        if call.raw.len() > BODY_MAX {
            return Err(413);
        }
        let body = call.json.unwrap_or(&Value::Null);
        if body
            .get("profile")
            .is_some_and(|s| s.as_str() != args["profile"].as_str())
        {
            return Err(400);
        }
        match op {
            "read_dashboard_backup_chunk" => p.backups().read_chunk(
                args["archive"].as_str().ok_or(400u16)?,
                args["offset"].as_u64().ok_or(400u16)?,
                args["length"].as_u64().ok_or(400u16)? as usize,
            ),
            "append_transfer_chunk" => {
                let offset = body["offset"].as_u64().ok_or(400u16)?;
                let field = |key: &str| {
                    if body[key].is_null() {
                        Ok("")
                    } else {
                        body[key].as_str().ok_or(400u16)
                    }
                };
                let id = field("upload_id")?;
                if id.is_empty() && !p.configured() {
                    return Err(409);
                }
                p.backups()
                    .append(id, offset, &decode_chunk(field("data")?)?)
            }
            "pack_transfer_profiles" => pack(p, body),
            "discard_transfer_pack" => p.backups().discard(body["archive"].as_str().ok_or(400u16)?),
            "list_receivable_names" => available_names(p.profiles_root(), p.hostname()),
            "restore_transfer" | "receive_transfer_profiles" => {
                if !p.configured() {
                    return Err(409);
                }
                let plan = if op == "restore_transfer" {
                    ImportPlan::Restore
                } else {
                    ImportPlan::Profiles(wanted(&body["profiles"])?)
                };
                self.runs.start(p, owner, body, plan)
            }
            "transfer_profiles_status" => {
                self.runs.status(args["action_id"].as_str().ok_or(404u16)?)
            }
            "undo_transfer_profiles" => {
                self.runs.undo(p, body["action_id"].as_str().ok_or(404u16)?)
            }
            _ => Err(403),
        }
    }
}
