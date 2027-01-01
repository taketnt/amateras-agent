//! File change keys, same-directory staging, atomic publication and JSON I/O.
use super::atomic_rename::rename_noreplace;
use serde_json::{Map, Value};
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::{
    fmt::Write as _,
    fs::{self, File, Metadata, OpenOptions},
    hash::{BuildHasher, RandomState},
    io::{self, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

pub type FileSignature = (i128, u64, u64, i128);
pub type FileCacheVersion = (i128, u64, u64, i128, String);
pub const RACY_MTIME_WINDOW_NS: i128 = 2_000_000_000;

fn nanos(time: SystemTime) -> i128 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_nanos() as i128,
        Err(e) => -(e.duration().as_nanos() as i128),
    }
}

pub fn file_signature(st: &Metadata) -> FileSignature {
    #[cfg(unix)]
    {
        (
            st.mtime() as i128 * 1_000_000_000 + st.mtime_nsec() as i128,
            st.len(),
            st.ino(),
            st.ctime() as i128 * 1_000_000_000 + st.ctime_nsec() as i128,
        )
    }
    #[cfg(not(unix))]
    {
        (
            st.modified().map(nanos).unwrap_or(0),
            st.len(),
            0,
            st.created().map(nanos).unwrap_or(0),
        )
    }
}

pub fn mtime_is_racy(mtime_ns: i128) -> bool {
    nanos(SystemTime::now()).saturating_sub(mtime_ns) < RACY_MTIME_WINDOW_NS
}

/// BLAKE2b with a 16-byte output parameter (RFC 7693). Only used to keep
/// cache keys byte-compatible, including when an entire block is the last one.
pub fn content_digest(data: &[u8]) -> String {
    const IV: [u64; 8] = [
        0x6a09e667f3bcc908,
        0xbb67ae8584caa73b,
        0x3c6ef372fe94f82b,
        0xa54ff53a5f1d36f1,
        0x510e527fade682d1,
        0x9b05688c2b3e6c1f,
        0x1f83d9abfb41bd6b,
        0x5be0cd19137e2179,
    ];
    const SIGMA: [[usize; 16]; 10] = [
        [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
        [14, 10, 4, 8, 9, 15, 13, 6, 1, 12, 0, 2, 11, 7, 5, 3],
        [11, 8, 12, 0, 5, 2, 15, 13, 10, 14, 3, 6, 7, 1, 9, 4],
        [7, 9, 3, 1, 13, 12, 11, 14, 2, 6, 5, 10, 4, 0, 15, 8],
        [9, 0, 5, 7, 2, 4, 10, 15, 14, 1, 11, 12, 6, 8, 3, 13],
        [2, 12, 6, 10, 0, 11, 8, 3, 4, 13, 7, 5, 15, 14, 1, 9],
        [12, 5, 1, 15, 14, 13, 4, 10, 0, 7, 6, 3, 9, 2, 8, 11],
        [13, 11, 7, 14, 12, 1, 3, 9, 5, 0, 15, 4, 8, 6, 2, 10],
        [6, 15, 14, 9, 11, 3, 0, 8, 12, 2, 13, 7, 1, 4, 10, 5],
        [10, 2, 8, 4, 7, 6, 1, 5, 15, 11, 9, 14, 3, 12, 13, 0],
    ];
    fn mix(v: &mut [u64; 16], [a, b, c, d]: [usize; 4], x: u64, y: u64) {
        v[a] = v[a].wrapping_add(v[b]).wrapping_add(x);
        v[d] = (v[d] ^ v[a]).rotate_right(32);
        v[c] = v[c].wrapping_add(v[d]);
        v[b] = (v[b] ^ v[c]).rotate_right(24);
        v[a] = v[a].wrapping_add(v[b]).wrapping_add(y);
        v[d] = (v[d] ^ v[a]).rotate_right(16);
        v[c] = v[c].wrapping_add(v[d]);
        v[b] = (v[b] ^ v[c]).rotate_right(63);
    }
    let mut h = IV;
    h[0] ^= 0x01010010;
    let mut start = 0;
    loop {
        let end = data.len().min(start + 128);
        let mut block = [0; 128];
        block[..end - start].copy_from_slice(&data[start..end]);
        let mut words = [0u64; 16];
        for (slot, bytes) in words.iter_mut().zip(block.chunks(8)) {
            *slot = u64::from_le_bytes(bytes.try_into().unwrap());
        }
        let mut v = [0u64; 16];
        v[..8].copy_from_slice(&h);
        v[8..].copy_from_slice(&IV);
        v[12] ^= end as u64;
        if end == data.len() {
            v[14] = !v[14];
        }
        for s in SIGMA.iter().cycle().take(12) {
            for i in 0..4 {
                mix(
                    &mut v,
                    [i, i + 4, i + 8, i + 12],
                    words[s[2 * i]],
                    words[s[2 * i + 1]],
                );
            }
            for i in 0..4 {
                mix(
                    &mut v,
                    [i, 4 + (i + 1) % 4, 8 + (i + 2) % 4, 12 + (i + 3) % 4],
                    words[s[8 + 2 * i]],
                    words[s[9 + 2 * i]],
                );
            }
        }
        for i in 0..8 {
            h[i] ^= v[i] ^ v[i + 8];
        }
        if end == data.len() {
            break;
        }
        start = end;
    }
    format!("{:016x}{:016x}", h[0].swap_bytes(), h[1].swap_bytes())
}

fn file_digest(path: &Path) -> String {
    match fs::read(path) {
        Ok(bytes) => content_digest(&bytes),
        Err(err) => match err.kind() {
            io::ErrorKind::PermissionDenied => "<PermissionError>",
            io::ErrorKind::NotFound => "<FileNotFoundError>",
            io::ErrorKind::IsADirectory => "<IsADirectoryError>",
            io::ErrorKind::NotADirectory => "<NotADirectoryError>",
            _ => "<OSError>",
        }
        .into(),
    }
}
pub fn racy_content_digest(path: &Path, sig: FileSignature) -> String {
    if mtime_is_racy(sig.0.max(sig.3)) {
        file_digest(path)
    } else {
        String::new()
    }
}

pub fn file_cache_version(
    path: &Path,
    st: Option<&Metadata>,
    always_digest: bool,
) -> io::Result<FileCacheVersion> {
    let sig = match st {
        Some(m) => file_signature(m),
        None => file_signature(&path.metadata()?),
    };
    let digest = if always_digest {
        file_digest(path)
    } else {
        racy_content_digest(path, sig)
    };
    Ok((sig.0, sig.1, sig.2, sig.3, digest))
}

pub fn preserve_file_mode(path: &Path) -> Option<u32> {
    #[cfg(unix)]
    {
        Some(path.metadata().ok()?.mode() & 0o7777)
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}
pub fn preserve_file_owner(path: &Path) -> Option<(u32, u32)> {
    #[cfg(unix)]
    {
        let info = path.metadata().ok()?;
        Some((info.uid(), info.gid()))
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}
pub fn restore_file_mode(path: &Path, mode: Option<u32>) {
    #[cfg(unix)]
    if let Some(m) = mode {
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(m));
    }
    #[cfg(not(unix))]
    let _ = (path, mode);
}
pub fn restore_file_owner(path: &Path, owner: Option<(u32, u32)>) {
    #[cfg(unix)]
    if let Some((uid, gid)) = owner {
        let _ = std::os::unix::fs::chown(path, Some(uid), Some(gid));
    }
    #[cfg(not(unix))]
    let _ = (path, owner);
}
/// Read the Linux mask without changing the process-wide umask. When unavailable,
/// retain the restrictive permissions of the staged file.
pub fn default_new_file_mode() -> Option<u32> {
    #[cfg(target_os = "linux")]
    {
        let status = fs::read_to_string("/proc/self/status").ok()?;
        let mask = status
            .lines()
            .find_map(|line| line.strip_prefix("Umask:"))?;
        Some(0o666 & !u32::from_str_radix(mask.trim(), 8).ok()?)
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}
fn parent(path: &Path) -> &Path {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

fn publish_path(path: &Path) -> io::Result<PathBuf> {
    let mut target = path.to_owned();
    for _ in 0..40 {
        match fs::symlink_metadata(&target) {
            Ok(m) if m.is_symlink() => target = parent(&target).join(fs::read_link(&target)?),
            Ok(_) => return Ok(target),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(target),
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidInput,
        "too many symbolic links",
    ))
}

pub fn fsync_directory(path: &Path) {
    #[cfg(unix)]
    if let Ok(dir) = File::open(path) {
        let _ = dir.sync_all();
    }
    #[cfg(not(unix))]
    let _ = path;
}

fn copy_fallback(src: &Path, dst: &Path) -> io::Result<()> {
    let source = File::open(src)?;
    let info = source.metadata()?;
    if !info.is_file() || dst.exists() && !dst.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected regular files",
        ));
    }
    #[cfg(unix)]
    if let Ok(other) = dst.metadata() {
        if (info.dev(), info.ino()) == (other.dev(), other.ino()) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "same file"));
        }
    }
    fs::copy(src, dst)?;
    if let Ok(file) = File::open(dst) {
        if let Ok(mtime) = info.modified() {
            let _ = file.set_modified(mtime);
        }
        let _ = file.sync_all();
    }
    fs::remove_file(src)
}

pub fn atomic_replace(tmp_path: &Path, target: &Path) -> io::Result<PathBuf> {
    let dest = publish_path(target)?;
    let rename = fs::rename(tmp_path, &dest);
    #[cfg(windows)]
    let rename = {
        let mut result = rename;
        for attempt in 0..4 {
            if !matches!(&result,Err(e) if matches!(e.raw_os_error(),Some(5|32|33))) {
                break;
            }
            let ms = (20u64 << attempt).min(100);
            let jitter = RandomState::new().hash_one(attempt) % (ms / 2 + 1);
            std::thread::sleep(std::time::Duration::from_millis(ms + jitter));
            result = fs::rename(tmp_path, &dest);
        }
        result
    };
    match rename {
        Ok(()) => (),
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::CrossesDevices | io::ErrorKind::ResourceBusy
            ) =>
        {
            copy_fallback(tmp_path, &dest)?
        }
        #[cfg(windows)]
        Err(e) if matches!(e.raw_os_error(), Some(5 | 32 | 33)) => {
            let data = fs::read(tmp_path)?;
            let mut file = OpenOptions::new().write(true).open(&dest)?;
            file.write_all(&data)?;
            file.set_len(data.len() as u64)?;
            let _ = file.sync_all();
            fs::remove_file(tmp_path)?;
        }
        Err(e) => return Err(e),
    }
    Ok(dest)
}

pub fn mkstemp_beside(target: &Path, prefix: &str, suffix: &str) -> io::Result<(File, PathBuf)> {
    let real = publish_path(target)?;
    let create = |dir: &Path| {
        let random = RandomState::new();
        for attempt in 0..128 {
            let name = format!("{prefix}{:016x}{suffix}", random.hash_one(attempt));
            if Path::new(&name).file_name() != Some(name.as_ref()) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "invalid temp file name",
                ));
            }
            let path = dir.join(name);
            let mut opts = OpenOptions::new();
            opts.read(true).write(true).create_new(true);
            #[cfg(unix)]
            opts.mode(0o600);
            match opts.open(&path) {
                Ok(f) => return Ok((f, path)),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "no unique staging file",
        ))
    };
    match create(parent(&real)) {
        Err(e)
            if e.kind() == io::ErrorKind::PermissionDenied && parent(&real) != parent(target) =>
        {
            create(parent(target))
        }
        other => other,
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

pub fn probe_atomic_write(path: &Path, size: u64) -> io::Result<()> {
    if !parent(path).is_dir() {
        return Ok(());
    }
    let current = if path.try_exists()? {
        path.metadata()?.len()
    } else {
        0
    };
    let mut remaining = current
        .checked_add(size)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "probe size overflow"))?;
    let (file, tmp) = mkstemp_beside(path, ".probe_", ".tmp")?;
    let _cleanup = Cleanup(tmp);
    let mut file = file;
    let zeros = [0u8; 65536];
    while remaining > 0 {
        let n = remaining.min(zeros.len() as u64) as usize;
        file.write_all(&zeros[..n])?;
        remaining -= n as u64;
    }
    file.sync_all()
}

pub fn publish_new_file(temporary: &Path, path: &Path) -> io::Result<bool> {
    let won = rename_noreplace(temporary, path)?;
    if won {
        fsync_directory(parent(path));
    }
    Ok(won)
}

/// Options shared by text, byte and JSON writes. Before publication a hook can
/// reject the staged write, leaving the destination untouched.
pub struct WriteOptions<'a> {
    pub tmp_prefix: &'a str,
    pub preserve_mode: bool,
    pub preserve_owner: bool,
    pub create_mode: Option<u32>,
    pub mode: Option<u32>,
    pub fsync: bool,
    pub fsync_dir: bool,
    pub before_replace: Option<&'a dyn Fn() -> io::Result<()>>,
}
impl Default for WriteOptions<'_> {
    fn default() -> Self {
        Self {
            tmp_prefix: ".tmp_",
            preserve_mode: false,
            preserve_owner: false,
            create_mode: None,
            mode: None,
            fsync: true,
            fsync_dir: false,
            before_replace: None,
        }
    }
}

fn create_parent(path: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    builder.mode(0o700);
    builder.create(parent(path))
}

pub fn atomic_write(
    path: &Path,
    options: &WriteOptions<'_>,
    write: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<()> {
    create_parent(path)?;
    let mode = options.mode.or_else(|| {
        if path.exists() {
            options
                .preserve_mode
                .then(|| preserve_file_mode(path))
                .flatten()
        } else {
            options.create_mode.or_else(default_new_file_mode)
        }
    });
    let owner = options
        .preserve_owner
        .then(|| preserve_file_owner(path))
        .flatten();
    let (file, tmp) = mkstemp_beside(path, options.tmp_prefix, ".tmp")?;
    let mut cleanup = Cleanup(tmp);
    {
        let mut file = file;
        write(&mut file)?;
        file.flush()?;
        #[cfg(unix)]
        if let Some(m) = mode {
            file.set_permissions(fs::Permissions::from_mode(m))?;
        }
        if options.fsync {
            file.sync_all()?;
        }
    }
    if let Some(hook) = options.before_replace {
        hook()?;
    }
    let dest = atomic_replace(&cleanup.0, path)?;
    cleanup.0.clear();
    restore_file_owner(&dest, owner);
    restore_file_mode(&dest, mode);
    if options.fsync_dir {
        fsync_directory(parent(&dest));
    }
    Ok(())
}

pub fn atomic_write_text(path: &Path, content: &str) -> io::Result<()> {
    atomic_write(path, &WriteOptions::default(), |f| {
        f.write_all(content.as_bytes())
    })
}
pub fn atomic_write_bytes(path: &Path, content: &[u8]) -> io::Result<()> {
    let options = WriteOptions {
        preserve_mode: true,
        ..Default::default()
    };
    atomic_write(path, &options, |f| f.write_all(content))
}

pub fn atomic_json_write(path: &Path, data: &Value) -> io::Result<()> {
    let prefix = format!(
        ".{}_",
        path.file_stem().unwrap_or_default().to_string_lossy()
    );
    let options = WriteOptions {
        tmp_prefix: &prefix,
        preserve_mode: true,
        preserve_owner: true,
        ..Default::default()
    };
    atomic_json_write_with(path, data, &options, false, true)
}

pub fn atomic_json_write_with(
    path: &Path,
    data: &Value,
    options: &WriteOptions<'_>,
    ensure_ascii: bool,
    pretty: bool,
) -> io::Result<()> {
    let text = if pretty {
        serde_json::to_string_pretty(data)?
    } else {
        serde_json::to_string(data)?
    };
    atomic_write(path, options, |file| {
        if !ensure_ascii {
            return file.write_all(text.as_bytes());
        }
        let mut ascii = String::new();
        for unit in text.encode_utf16() {
            if unit < 127 {
                ascii.push(unit as u8 as char);
            } else {
                write!(ascii, "\\u{unit:04x}").unwrap();
            }
        }
        file.write_all(ascii.as_bytes())
    })
}
pub fn safe_json_loads(text: &str, default: Value) -> Value {
    serde_json::from_str(text).unwrap_or(default)
}
pub fn read_json_or_empty(path: &Path) -> Map<String, Value> {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(s.strip_prefix('\u{FEFF}').unwrap_or(&s)).ok())
        .unwrap_or_default()
}
pub fn warn_if_credential_file_broadly_readable(path: &Path, label: &str) -> bool {
    if let Some(mode) = preserve_file_mode(path).filter(|m| m & 0o044 != 0) {
        eprintln!("{label} {:?} is group/world-readable (mode 0{mode:o}) and contains secrets. Run chmod 600 {:?}",path.file_name().unwrap_or_default(),path);
        return true;
    }
    false
}

// Match a single file name. Never walk into subdirectories or follow a
// directory symlink during age-based cleanup.
fn matches_name(pattern: &str, name: &str) -> bool {
    let p = pattern.chars().collect::<Vec<_>>();
    let (mut i, mut star) = (0, None);
    let chars = name.chars().collect::<Vec<_>>();
    let mut j = 0;
    while j < chars.len() {
        match p.get(i) {
            Some('*') => {
                i += 1;
                star = Some((i, j));
            }
            Some(c) if *c == '?' || *c == chars[j] => {
                i += 1;
                j += 1;
            }
            _ => {
                if let Some((next, previous)) = star {
                    i = next;
                    j = previous + 1;
                    star = Some((i, j));
                } else {
                    return false;
                }
            }
        }
    }
    p[i..].iter().all(|c| *c == '*')
}
pub fn unlink_files_older_than(
    directory: &Path,
    pattern: &str,
    max_age_seconds: f64,
    now: Option<f64>,
) -> usize {
    let cutoff = now.unwrap_or_else(|| nanos(SystemTime::now()) as f64 / 1e9) - max_age_seconds;
    let Ok(entries) = fs::read_dir(directory) else {
        return 0;
    };
    entries
        .flatten()
        .filter(|item| {
            let path = item.path();
            matches_name(pattern, &item.file_name().to_string_lossy())
                && path.metadata().is_ok_and(|m| {
                    m.is_file() && m.modified().is_ok_and(|t| nanos(t) as f64 / 1e9 < cutoff)
                })
                && fs::remove_file(path).is_ok()
        })
        .count()
}

pub fn rmtree_readonly(path: &Path, ignore_errors: bool) -> io::Result<()> {
    fn enable_removal(path: &Path) -> io::Result<()> {
        let meta = path.symlink_metadata()?;
        if meta.is_symlink() {
            return Ok(());
        }
        if meta.is_dir() {
            #[cfg(unix)]
            fs::set_permissions(path, fs::Permissions::from_mode(meta.mode() | 0o700))?;
            for entry in fs::read_dir(path)? {
                enable_removal(&entry?.path())?;
            }
        }
        #[cfg(windows)]
        {
            let mut perms = meta.permissions();
            perms.set_readonly(false);
            fs::set_permissions(path, perms)?;
        }
        Ok(())
    }
    let remove = || {
        if path.symlink_metadata()?.is_symlink() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "cannot recursively remove a symlink",
            ));
        }
        match fs::remove_dir_all(path) {
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                enable_removal(path)?;
                fs::remove_dir_all(path)
            }
            other => other,
        }
    };
    let result = remove();
    if ignore_errors {
        Ok(())
    } else {
        result
    }
}

pub fn matches_yaml11_ambiguous_words(value: &str) -> bool {
    matches!(
        value,
        "y" | "n" | "yes" | "no" | "true" | "false" | "on" | "off" | "null" | "~"
    )
}

pub const REPLACE_RETRY_ATTEMPTS: usize = 4;
pub const REPLACE_RETRY_BASE_DELAY_S: f64 = 0.02;
pub const REPLACE_RETRY_MAX_DELAY_S: f64 = 0.1;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    struct Directory(PathBuf);
    impl Drop for Directory {
        fn drop(&mut self) {
            let _ = rmtree_readonly(&self.0, true);
        }
    }
    fn temp() -> Directory {
        let dir = std::env::temp_dir().join(format!(
            "amateras-{:x}",
            RandomState::new().hash_one("files")
        ));
        fs::create_dir(&dir).unwrap();
        Directory(dir)
    }
    #[test]
    fn digest_matches_python_across_block_boundaries() {
        assert_eq!(content_digest(b""), "cae66941d9efbd404e4d88758ea67670");
        assert_eq!(content_digest(b"abc"), "cf4ab791c62b8d2b2109c90275287816");
        assert_eq!(
            content_digest(&(0..128).collect::<Vec<u8>>()),
            "a74787004ef589e31149183900d0294a"
        );
        assert_eq!(
            content_digest(&(0..=255).collect::<Vec<u8>>()),
            "c2472c0ac37a8dbdb25f05ada0d82643"
        );
    }
    #[test]
    fn rollback_removes_temporary_and_keeps_destination() {
        let d = temp();
        let path = d.0.join("x");
        atomic_write_text(&path, "old").unwrap();
        probe_atomic_write(&path, 70000).unwrap();
        let reject = || Err(io::Error::other("refuse"));
        let options = WriteOptions {
            before_replace: Some(&reject),
            ..Default::default()
        };
        assert!(atomic_write(&path, &options, |f| f.write_all(b"new")).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"old");
        assert_eq!(fs::read_dir(&d.0).unwrap().count(), 1);
    }
    #[test]
    fn json_handles_bom_and_malformed_input() {
        let d = temp();
        let path = d.0.join("config");
        atomic_write_text(&path, "\u{feff}{\"x\":true}").unwrap();
        assert_eq!(read_json_or_empty(&path)["x"], true);
        atomic_json_write(&path, &json!([])).unwrap();
        assert!(read_json_or_empty(&path).is_empty());
        atomic_json_write_with(
            &path,
            &json!({"x":"😀"}),
            &WriteOptions::default(),
            true,
            false,
        )
        .unwrap();
        assert!(fs::read(&path).unwrap().is_ascii());
        assert_eq!(read_json_or_empty(&path)["x"], "😀");
        assert_eq!(safe_json_loads("{", json!(42)), 42);
    }
    #[cfg(unix)]
    #[test]
    fn symlink_survives_and_metadata_is_restored() {
        let d = temp();
        let link = d.0.join("config");
        let target = d.0.join("actual");
        std::os::unix::fs::symlink("actual", &link).unwrap();
        atomic_write_text(&link, "abc").unwrap();
        assert!(link.is_symlink());
        restore_file_mode(&target, Some(0o640));
        let sig = file_cache_version(&link, None, true).unwrap();
        atomic_write_bytes(&link, b"xyz").unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"xyz");
        assert_ne!(file_cache_version(&link, None, true).unwrap(), sig);
        assert_eq!(preserve_file_mode(&target), Some(0o640));
        assert!(warn_if_credential_file_broadly_readable(&link, "test"));
        assert!(link.is_symlink());
    }
    #[test]
    fn cleanup_only_old_matching_files() {
        let d = temp();
        let path = d.0.join("f.tmp");
        fs::write(&path, b"data").unwrap();
        fs::create_dir(d.0.join("dir.tmp")).unwrap();
        fs::write(d.0.join("f.txt"), b"keep").unwrap();
        assert_eq!(unlink_files_older_than(&d.0, "*.tmp", 60.0, Some(0.0)), 0);
        assert_eq!(unlink_files_older_than(&d.0, "?.tmp", 0.0, Some(4e9)), 1);
        assert_eq!(fs::read_dir(&d.0).unwrap().count(), 2);
    }

    #[test]
    fn exclusive_publication_consumes_only_the_winning_file() {
        let directory = temp();
        let stage = directory.0.join("stage");
        let dest = directory.0.join("dest");
        fs::write(&stage, b"first").unwrap();
        assert!(publish_new_file(&stage, &dest).unwrap());
        assert!(!stage.exists());
        fs::write(&stage, b"second").unwrap();
        assert!(!publish_new_file(&stage, &dest).unwrap());
        assert_eq!(fs::read(&stage).unwrap(), b"second");
        assert_eq!(fs::read(&dest).unwrap(), b"first");
    }
}
