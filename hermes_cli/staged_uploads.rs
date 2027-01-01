//! Profile-local publication of browser files and redemption of their receipts.
use super::{
    home_layout::{HomeLayout, ProfileState},
    web_upload_limit::{CHAT_MEDIA_MAX_BYTES, WEBAPP_ATTACHMENT_MAX_BYTES},
};
use serde_json::{json, Value};
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::{
    fmt::Write as _,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub const RETENTION: Duration = Duration::from_secs(7 * 86400);
fn sanitize(text: &str, separator: char) -> String {
    let mut clean = String::new();
    let mut replacing = false;
    for c in text.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
            clean.push(c);
            replacing = false
        } else if !replacing {
            clean.push(separator);
            replacing = true
        }
    }
    clean
}
pub fn safe_filename(raw: &str) -> String {
    let leaf = raw.rsplit(['/', '\\']).next().unwrap_or("");
    let path = Path::new(leaf);
    let base = sanitize(path.file_stem().and_then(|s| s.to_str()).unwrap_or(""), '-');
    let base = base.trim_matches(['.', '-']);
    let base = if base.is_empty() { "attachment" } else { base };
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| format!(".{}", sanitize(s, '-')))
        .unwrap_or_default();
    let ext = ext.trim_end_matches(['.', '-']);
    let ext = &ext[..ext.len().min(119)];
    format!("{}{}", &base[..base.len().min(120 - ext.len())], ext)
}
pub fn media_stem(raw: &str, clip: bool) -> String {
    let name = sanitize(raw, '_');
    let stem = name.trim_matches(['.', '_', '-']);
    if stem.is_empty() {
        if clip {
            "clip".into()
        } else {
            "pasted-image".into()
        }
    } else {
        stem[..stem.len().min(180)].into()
    }
}
fn token<const N: usize>() -> Result<String, u16> {
    let mut buf = [0; N];
    File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut buf))
        .map_err(|_| 500u16)?;
    let mut out = String::with_capacity(N * 2);
    for b in buf {
        write!(&mut out, "{b:02x}").map_err(|_| 500u16)?;
    }
    Ok(out)
}
fn status(e: io::Error) -> u16 {
    match e.kind() {
        io::ErrorKind::NotFound => 404,
        io::ErrorKind::PermissionDenied => 403,
        io::ErrorKind::AlreadyExists => 409,
        _ => 500,
    }
}
pub fn live_home(home: &Path) -> Result<PathBuf, u16> {
    if !home.is_absolute() || home.is_symlink() {
        return Err(403);
    }
    if HomeLayout::for_home(home.to_owned()).profile_state() != ProfileState::Live {
        return Err(404);
    }
    let resolved = home.canonicalize().map_err(status)?;
    if HomeLayout::for_home(resolved.clone()).profile_state() != ProfileState::Live {
        return Err(404);
    }
    Ok(resolved)
}
fn directory(home: &Path, name: &str, create: bool) -> Result<PathBuf, u16> {
    let root = live_home(home)?;
    let dir = root.join(name);
    if create {
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        builder.mode(0o700);
        if let Err(e) = builder.create(&dir) {
            if e.kind() != io::ErrorKind::AlreadyExists {
                return Err(status(e));
            }
        }
    }
    let m = dir.symlink_metadata().map_err(status)?;
    if !m.is_dir() || dir.canonicalize().map_err(status)? != dir {
        return Err(403);
    }
    #[cfg(unix)]
    if create && m.mode() & 0o777 != 0o700 {
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).map_err(status)?;
    }
    Ok(dir)
}
fn same_file(a: &fs::Metadata, b: &fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        a.dev() == b.dev() && a.ino() == b.ino() && b.nlink() == 1
    }
    #[cfg(not(unix))]
    {
        a.is_file() && b.is_file() && a.created().ok() == b.created().ok()
    }
}
struct Pending {
    target: PathBuf,
    identity: fs::Metadata,
    committed: bool,
}
impl Drop for Pending {
    fn drop(&mut self) {
        if !self.committed
            && self
                .target
                .symlink_metadata()
                .is_ok_and(|m| same_file(&self.identity, &m))
        {
            let _ = fs::remove_file(&self.target);
        }
    }
}
fn publish(
    home: &Path,
    root: &Path,
    name: &str,
    mut source: impl Read,
    limit: u64,
) -> Result<(PathBuf, u64), u16> {
    if !root.symlink_metadata().is_ok_and(|m| m.is_dir())
        || root.parent() != Some(live_home(home)?.as_path())
    {
        return Err(403);
    }
    let path = root.join(name);
    if path.parent() != Some(root) || name.contains(['/', '\\', '\0']) {
        return Err(400);
    }
    if path.symlink_metadata().is_ok() {
        return Err(409);
    }
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    options.mode(0o600);
    let mut file = options.open(&path).map_err(status)?;
    let mut pending = Pending {
        target: path.clone(),
        identity: file.metadata().map_err(status)?,
        committed: false,
    };
    let mut buffer = vec![0; 64 * 1024];
    let mut size = 0;
    loop {
        let cap = buffer.len().min(
            limit
                .saturating_sub(size)
                .saturating_add(1)
                .try_into()
                .unwrap_or(usize::MAX),
        );
        let n = match source.read(&mut buffer[..cap]) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(status(e)),
        };
        size += n as u64;
        if size > limit {
            return Err(413);
        }
        file.write_all(&buffer[..n]).map_err(status)?;
    }
    file.sync_all().map_err(status)?;
    if root.parent() != Some(live_home(home)?.as_path())
        || path.canonicalize().map_err(status)? != path
        || !same_file(&pending.identity, &path.symlink_metadata().map_err(status)?)
    {
        return Err(403);
    }
    pending.committed = true;
    Ok((path, size))
}
fn prune(root: &Path, now: SystemTime) {
    let Ok(entries) = root.read_dir() else { return };
    for entry in entries.flatten() {
        if !entry.file_name().to_string_lossy().starts_with("web-") {
            continue;
        }
        let path = entry.path();
        if path.symlink_metadata().is_ok_and(|m| {
            m.is_file()
                && m.modified()
                    .ok()
                    .and_then(|t| now.duration_since(t).ok())
                    .is_some_and(|age| age > RETENTION)
        }) {
            let _ = fs::remove_file(path);
        }
    }
}
pub fn publish_staged_upload(
    home: &Path,
    filename: &str,
    source: impl Read,
) -> Result<(PathBuf, u64), u16> {
    let root = directory(home, "uploads", true)?;
    prune(&root, SystemTime::now());
    let name = format!("web-{}-{}", token::<8>()?, safe_filename(filename));
    publish(
        home,
        &root,
        &name,
        source,
        WEBAPP_ATTACHMENT_MAX_BYTES as u64,
    )
}
pub fn publish_chat_media(
    home: &Path,
    stem: &str,
    ext: &str,
    clip: bool,
    data: &[u8],
) -> Result<PathBuf, u16> {
    if !ext.starts_with('.')
        || !(2..=10).contains(&ext.len())
        || !ext[1..].bytes().all(|b| b.is_ascii_alphanumeric())
    {
        return Err(400);
    }
    let root = directory(home, "images", true)?;
    let iso = crate::cron::jobs_time::utc_iso(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| 500u16)?
            .as_secs_f64(),
    );
    let stamp = iso
        .chars()
        .filter(char::is_ascii_digit)
        .take(14)
        .collect::<String>();
    if stamp.len() != 14 {
        return Err(500);
    }
    let name = format!(
        "dashboard_{}_{}_{}_{}{}",
        &stamp[..8],
        &stamp[8..],
        token::<4>()?,
        media_stem(stem, clip),
        ext
    );
    publish(home, &root, &name, data, CHAT_MEDIA_MAX_BYTES as u64).map(|v| v.0)
}
pub(crate) fn publish_attachment(
    home: &Path,
    filename: &str,
    source: impl Read,
    limit: u64,
) -> Result<PathBuf, u16> {
    let root = directory(home, "attachments", true)?;
    let file = Path::new(filename);
    let stem = file.file_stem().and_then(|s| s.to_str()).ok_or(400u16)?;
    let ext = file
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| format!(".{s}"))
        .unwrap_or_default();
    let mut reader = source;
    for counter in 1..=10000 {
        let name = if counter == 1 {
            filename.to_owned()
        } else {
            format!("{stem}-{counter}{ext}")
        };
        match publish(home, &root, &name, &mut reader, limit) {
            Err(409) => continue,
            other => return other.map(|v| v.0),
        }
    }
    Err(409)
}

pub fn staged_upload_descriptor(
    path: &Path,
    home: &Path,
    install_id: Option<&str>,
) -> Option<Value> {
    let id = install_id.filter(|s| !s.trim().is_empty())?;
    Some(json!({"path":path.to_str()?,"profile_home":home.to_str()?,"install_id":id}))
}
pub fn parse_staged_upload<'a>(d: &'a Value, id: &str) -> Result<(&'a Path, &'a Path), u16> {
    if !d.is_object() {
        return Err(400);
    }
    if id.trim().is_empty() || d["install_id"].as_str() != Some(id) {
        return Err(403);
    }
    let path = |k: &str| {
        d[k].as_str()
            .filter(|s| !s.is_empty() && !s.contains('\0'))
            .map(Path::new)
            .ok_or(400u16)
    };
    Ok((path("profile_home")?, path("path")?))
}
pub fn resolve_staged_upload(home: &Path, path: &Path) -> Result<PathBuf, u16> {
    let root = directory(home, "uploads", false)?;
    if path.parent() != Some(&root)
        || !path
            .file_name()
            .is_some_and(|s| s.to_string_lossy().starts_with("web-"))
    {
        return Err(403);
    }
    let m = path.symlink_metadata().map_err(status)?;
    if !m.is_file() || !same_file(&m, &m) || path.canonicalize().map_err(status)? != path {
        return Err(403);
    }
    if m.len() > WEBAPP_ATTACHMENT_MAX_BYTES as u64 {
        return Err(413);
    }
    Ok(path.to_owned())
}
pub fn is_staged_upload(home: &Path, path: &Path) -> bool {
    resolve_staged_upload(home, path).is_ok()
}
pub fn open_receipt(d: &Value, id: &str, allowed: &[PathBuf]) -> Result<(PathBuf, File), u16> {
    let (home, path) = parse_staged_upload(d, id)?;
    if !allowed.iter().any(|p| p == home) {
        return Err(403);
    }
    let target = resolve_staged_upload(home, path)?;
    let before = target.symlink_metadata().map_err(status)?;
    let file = File::open(&target).map_err(status)?;
    if !same_file(&before, &file.metadata().map_err(status)?) {
        return Err(403);
    }
    resolve_staged_upload(home, &target)?;
    Ok((target, file))
}
