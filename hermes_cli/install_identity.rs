//! Install-wide identity. Callers pass the shared root, never a profile home.
use crate::utils::files::{atomic_write, WriteOptions};
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};

static PUBLICATION: Mutex<()> = Mutex::new(());
static CACHE: Mutex<Option<(PathBuf, String)>> = Mutex::new(None);

fn read_existing(path: &Path) -> io::Result<Option<String>> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let id = text
        .trim_start_matches('\u{feff}')
        .trim()
        .to_ascii_lowercase();
    Ok((id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())).then_some(id))
}

fn publish(root: &Path, random: impl FnOnce() -> io::Result<[u8; 16]>) -> io::Result<String> {
    let _guard = PUBLICATION.lock().unwrap_or_else(|e| e.into_inner());
    let path = root.join("install_id");
    if let Ok(Some(id)) = read_existing(&path) {
        return Ok(id);
    }
    let mut dir = fs::DirBuilder::new();
    dir.recursive(true);
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        dir.mode(0o700);
        options.mode(0o600);
    }
    dir.create(root)?;
    // Use the existing SQLite dependency as a cross-process writer lock on
    // Rust 1.85. No schema or identity is stored in the lock file. Closing
    // the connection releases the reservation, including on early returns.
    let lock_path = root.join(".install_id.lock");
    drop(options.open(&lock_path)?);
    let lock = rusqlite::Connection::open_with_flags(
        &lock_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE,
    )
    .map_err(io::Error::other)?;
    lock.busy_timeout(std::time::Duration::from_secs(10))
        .map_err(io::Error::other)?;
    lock.execute_batch("BEGIN IMMEDIATE")
        .map_err(io::Error::other)?;
    if let Some(id) = read_existing(&path)? {
        return Ok(id);
    }
    let mut bytes = random()?;
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let opts = WriteOptions {
        tmp_prefix: ".install_id-",
        fsync_dir: true,
        mode: Some(0o600),
        ..Default::default()
    };
    atomic_write(&path, &opts, |out| {
        writeln!(out, "{:032x}", u128::from_be_bytes(bytes))
    })?;
    read_existing(&path)?.ok_or_else(|| io::Error::other("invalid persisted install id"))
}

/// Supply 16 fresh OS random bytes only when the locked file needs an identity.
pub fn read_or_create_install_id(
    root: &Path,
    random: impl FnOnce() -> io::Result<[u8; 16]>,
) -> Option<String> {
    publish(root, random).ok()
}

pub fn get_install_id(
    root: &Path,
    random: impl FnOnce() -> io::Result<[u8; 16]>,
) -> Option<String> {
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((cached_root, value)) = cache.as_ref() {
        if cached_root == root {
            return Some(value.clone());
        }
    }
    let value = read_or_create_install_id(root, random)?;
    *cache = Some((root.to_owned(), value.clone()));
    Some(value)
}

crate::native::patterns::compiled!(INSTALL_ID_PATTERN, r#"\A(?:^[0-9a-f]{32}$)\z"#);

crate::native::inputs::fields! {
    @module option_inputs;
    TargetCache {
        root,
        value,
    }
}

crate::native::inputs::assign! {
    TargetCache {
        set_root ["root"],
        set_value ["value"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persistent_uuid_survives_racing_publishers_and_read_errors() {
        let root = std::env::temp_dir().join(format!("amateras-install-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let path = root.join("install_id");
        fs::write(&path, [0xff]).unwrap();
        assert_eq!(read_or_create_install_id(&root, || panic!()), None);
        assert_eq!(fs::read(&path).unwrap(), [0xff]);
        fs::write(&path, "broken").unwrap();
        std::thread::scope(|scope| {
            let tasks: Vec<_> = (0..8)
                .map(|i| {
                    let root = &root;
                    scope.spawn(move || read_or_create_install_id(root, || Ok([i; 16])).unwrap())
                })
                .collect();
            let id = tasks
                .into_iter()
                .map(|t| t.join().unwrap())
                .collect::<Vec<_>>();
            assert!(id.iter().all(|v| v == &id[0]));
            assert_eq!(&id[0][12..13], "4");
            assert_eq!(&id[0][16..17], "8");
            assert_eq!(get_install_id(&root, || panic!()).as_ref(), Some(&id[0]));
        });
        fs::remove_dir_all(root).unwrap();
    }
}
