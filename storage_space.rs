//! Explicit reserve management for a shared Amateras root. No startup writes.
use std::{
    fs::{self, OpenOptions},
    io::{self, Read, Write},
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    },
};
const RESERVE: &str = ".disk_reserve";
static GUARD: Mutex<()> = Mutex::new(());
fn full(error: &io::Error) -> bool {
    #[cfg(target_os = "linux")]
    {
        matches!(error.raw_os_error(), Some(28 | 122))
    }
    #[cfg(target_os = "macos")]
    {
        matches!(error.raw_os_error(), Some(28 | 69))
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        error.kind() == io::ErrorKind::StorageFull
    }
}
fn create(path: &Path) -> io::Result<fs::File> {
    let mut options = OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}
pub fn no_space_at(dir: &Path) -> bool {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let tmp = dir.join(format!(
        ".space-probe-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let mut f = match create(&tmp) {
        Ok(f) => f,
        Err(e) => return full(&e),
    };
    let result = f.write_all(&[0; 4096]);
    drop(f);
    let _ = fs::remove_file(tmp);
    result.is_err_and(|e| full(&e))
}
fn release(root: &Path) -> bool {
    let p = root.join(RESERVE);
    p.symlink_metadata().is_ok_and(|m| m.is_file()) && fs::remove_file(p).is_ok()
}
pub fn release_reserve(root: &Path) -> bool {
    let _guard = GUARD.lock().unwrap();
    release(root)
}
pub fn release_reserve_if_full(root: &Path) -> bool {
    let _guard = GUARD.lock().unwrap();
    root.join(RESERVE).exists() && no_space_at(root) && release(root)
}
/// Supply a live free-space sample and a host random-byte reader. Call only on an explicit resize.
pub fn ensure_reserve(
    root: &Path,
    megabytes: u64,
    free: impl FnOnce(&Path) -> io::Result<u64>,
    random: &mut impl Read,
) -> io::Result<()> {
    let _guard = GUARD.lock().unwrap();
    let path = root.join(RESERVE);
    let size = megabytes
        .checked_mul(1 << 20)
        .ok_or(io::ErrorKind::InvalidInput)?;
    let needed = size.checked_mul(16).ok_or(io::ErrorKind::InvalidInput)?;
    match path.symlink_metadata() {
        Ok(meta) if !meta.is_file() => return Err(io::ErrorKind::InvalidInput.into()),
        Ok(meta) if size > 0 && meta.len() == size => return Ok(()),
        Ok(_) => fs::remove_file(&path)?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(e),
    }
    if size == 0 || free(root)? < needed {
        return Ok(());
    }
    let mut file = create(&path)?;
    let mut block = vec![0; 1 << 20];
    for _ in 0..megabytes {
        if let Err(e) = random
            .read_exact(&mut block)
            .and_then(|_| file.write_all(&block))
        {
            drop(file);
            let _ = fs::remove_file(path);
            return Err(e);
        }
    }
    Ok(())
}
