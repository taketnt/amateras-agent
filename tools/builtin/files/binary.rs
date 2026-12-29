pub const BINARY_EXTENSIONS: &[&str] = &[
    ".png", ".jpg", ".jpeg", ".gif", ".bmp", ".ico", ".webp", ".tiff", ".tif", ".mp4", ".mov",
    ".avi", ".mkv", ".webm", ".wmv", ".flv", ".m4v", ".mpeg", ".mpg", ".mp3", ".wav", ".ogg",
    ".flac", ".aac", ".m4a", ".wma", ".aiff", ".opus", ".zip", ".tar", ".gz", ".bz2", ".7z",
    ".rar", ".xz", ".z", ".tgz", ".iso", ".exe", ".dll", ".so", ".dylib", ".bin", ".o", ".a",
    ".obj", ".lib", ".app", ".msi", ".deb", ".rpm", ".doc", ".docx", ".xls", ".xlsx", ".ppt",
    ".pptx", ".odt", ".ods", ".odp", ".ttf", ".otf", ".woff", ".woff2", ".eot", ".pyc", ".pyo",
    ".class", ".jar", ".war", ".ear", ".node", ".wasm", ".rlib", ".sqlite", ".sqlite3", ".db",
    ".mdb", ".idx", ".psd", ".ai", ".eps", ".sketch", ".fig", ".xd", ".blend", ".3ds", ".max",
    ".swf", ".fla", ".lockb", ".dat", ".data",
];
pub const OPAQUE_DOCUMENT_EXTENSIONS: &[&str] = &[
    ".doc", ".docx", ".docm", ".xls", ".xlsx", ".xlsm", ".xlsb", ".ppt", ".pps", ".pot", ".pptx",
    ".pptm", ".ppsx", ".ppsm", ".odt", ".ods", ".odp", ".rtf", ".epub",
];
pub const SQLITE_EXTENSIONS: &[&str] = &[".db", ".sqlite", ".sqlite3"];
fn lower_suffix(path: &str) -> String {
    path.rfind('.')
        .map(|i| path[i..].to_lowercase())
        .unwrap_or_default()
}
pub fn is_sqlite_database(path: &str) -> bool {
    SQLITE_EXTENSIONS.contains(&lower_suffix(path).as_str())
}
pub fn is_sqlite_sidecar(path: &str) -> bool {
    let suffix = lower_suffix(path);
    ["-wal", "-shm", "-journal"].iter().any(|m| {
        suffix
            .strip_suffix(*m)
            .is_some_and(|s| SQLITE_EXTENSIONS.contains(&s))
    })
}
pub fn has_binary_extension(path: &str) -> bool {
    is_sqlite_sidecar(path) || BINARY_EXTENSIONS.contains(&lower_suffix(path).as_str())
}
pub fn has_opaque_document_extension(path: &str) -> bool {
    OPAQUE_DOCUMENT_EXTENSIONS.contains(&lower_suffix(path).as_str())
}
pub fn is_pdf_path(path: &str) -> bool {
    lower_suffix(path) == ".pdf"
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sidecars() {
        assert!(has_binary_extension("q.DB-wAl"));
        assert!(!is_sqlite_database("q.DB-wAl"));
        assert!(!is_sqlite_sidecar("a.txt-wal"));
    }
}
