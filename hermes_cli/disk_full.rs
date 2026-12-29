use crate::storage_space::release_reserve_if_full;
use crate::storage_user_copy::{disk_full_notice, reserve_release_notice};
use std::{io, path::Path};

pub fn survives_full_disk<T>(
    root: &Path,
    destination: Option<&Path>,
    warn: impl FnOnce(&str),
    entry: impl FnOnce() -> io::Result<T>,
) -> io::Result<T> {
    if release_reserve_if_full(root) {
        warn(&reserve_release_notice(root));
    }
    entry().map_err(|error| {
        if !matches!(
            error.kind(),
            io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded
        ) {
            return error;
        }
        let dir = destination
            .and_then(Path::parent)
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(root);
        io::Error::new(
            error.kind(),
            disk_full_notice("This command could not finish.", dir),
        )
    })
}
