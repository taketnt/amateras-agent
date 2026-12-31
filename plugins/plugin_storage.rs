//! Persistent data belongs to the active profile, outside the plugin install tree.
use crate::amateras_constants::get_amateras_home;
use rusqlite::{Connection, OpenFlags};
use std::{
    fs, io,
    path::{Path, PathBuf},
};
fn child(parent: &Path, name: &str) -> io::Result<PathBuf> {
    let p = parent.join(name);
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    if let Err(e) = builder.create(&p) {
        if e.kind() != io::ErrorKind::AlreadyExists {
            return Err(e);
        }
    }
    if !p.symlink_metadata()?.is_dir() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(p)
}
pub fn plugin_data_dir(name: &str) -> io::Result<PathBuf> {
    if name.len() > 64
        || !name
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        || name.contains("..")
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let home = get_amateras_home()
        .map_err(io::Error::other)?
        .canonicalize()?;
    child(&child(&home, "plugin-data")?, name)
}
/// WAL eligibility must be supplied by the host's SQLite policy.
pub fn plugin_db(
    name: &str,
    filename: Option<&str>,
    wal_allowed: bool,
) -> Result<Connection, String> {
    let filename = filename.unwrap_or("data.db");
    if filename.contains(['/', char::from(92), ':', char::from(0)])
        || Path::new(filename).file_name().is_none()
    {
        return Err("invalid plugin db filename".into());
    }
    let path = plugin_data_dir(name)
        .map_err(|e| e.to_string())?
        .join(filename);
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_CREATE
        | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    let db = Connection::open_with_flags(path, flags).map_err(|e| e.to_string())?;
    db.pragma_update(None, "foreign_keys", true)
        .map_err(|e| e.to_string())?;
    if !wal_allowed || db.pragma_update(None, "journal_mode", "WAL").is_err() {
        db.pragma_update(None, "journal_mode", "DELETE")
            .map_err(|e| e.to_string())?;
    }
    Ok(db)
}

crate::native::patterns::compiled!(NAME_PATTERN, r#"\A(?:^[a-zA-Z0-9][a-zA-Z0-9._-]{0,63}$)\z"#);
