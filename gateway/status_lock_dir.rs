use std::{
    collections::HashSet,
    io,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
};
static WARNED: LazyLock<Mutex<HashSet<PathBuf>>> = LazyLock::new(Default::default);
pub fn unusable_lock_dir(
    path: &Path,
    error: &io::Error,
    report: impl FnOnce(bool, &Path, &io::Error),
) -> io::Error {
    let first = WARNED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(path.into());
    report(first, path, error);
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        format!(
            "gateway lock directory is not usable: {}: {error}",
            path.display()
        ),
    )
}
pub fn unusable_lock_dir_recovered(path: &Path) {
    WARNED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(path);
}
pub fn reset_unusable_lock_dir_reports() {
    WARNED.lock().unwrap_or_else(|e| e.into_inner()).clear()
}
pub fn unusable_lock_dir_reported(path: &Path) -> bool {
    WARNED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .contains(path)
}
