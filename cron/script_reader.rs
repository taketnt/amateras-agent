use std::fs::{self, OpenOptions};
use std::io::Read;
use std::path::Path;

pub const BINARY_SNIFF_BYTES: usize = 4096;
const BINARY_MAGICS: &[&[u8]] = &[
    b"\x7fELF",
    b"\xfe\xed\xfa\xce",
    b"\xfe\xed\xfa\xcf",
    b"\xce\xfa\xed\xfe",
    b"\xcf\xfa\xed\xfe",
    b"\xca\xfe\xba\xbe",
    b"MZ",
    b"!<arch>",
    b"\x1f\x8b",
    b"PK\x03\x04",
];

pub fn has_binary_magic(data: &[u8]) -> bool {
    !data.starts_with(b"#!") && BINARY_MAGICS.iter().any(|magic| data.starts_with(magic))
}

fn cloud_parts(path: &Path) -> bool {
    let mut library = false;
    for part in path.components() {
        let name = part.as_os_str().to_str();
        if library && matches!(name, Some("Mobile Documents" | "CloudStorage")) {
            return true;
        }
        library = name == Some("Library");
    }
    false
}

pub fn on_cloud_path(path: &Path) -> bool {
    cloud_parts(path) || path.canonicalize().is_ok_and(|p| cloud_parts(&p))
}

/// The caller is responsible for resolving the approved scripts root first.
pub fn read_script(path: &Path, byte_limit: usize) -> Vec<u8> {
    if on_cloud_path(path) {
        return b"Ucloud".to_vec();
    }
    let Ok(meta) = fs::metadata(path) else {
        return b"S".to_vec();
    };
    if meta.is_dir() {
        return b"S".to_vec();
    }
    if !meta.is_file() {
        return b"Uspecial".to_vec();
    }
    let mut opts = OpenOptions::new();
    opts.read(true);
    // O_NONBLOCK prevents waiting on a pipe swapped in after metadata().
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(if cfg!(target_os = "linux") { 0o4000 } else { 4 });
    }
    let Ok(mut file) = opts.open(path) else {
        return b"S".to_vec();
    };
    let Ok(actual) = file.metadata() else {
        return b"S".to_vec();
    };
    if !actual.is_file() {
        return b"Uspecial".to_vec();
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if (actual.dev(), actual.ino()) != (meta.dev(), meta.ino()) {
            return b"Uspecial".to_vec();
        }
    }
    let mut data = Vec::new();
    if (&mut file)
        .take(BINARY_SNIFF_BYTES as u64)
        .read_to_end(&mut data)
        .is_err()
        || has_binary_magic(&data)
    {
        return b"S".to_vec();
    }
    if actual.len() > byte_limit as u64 || data.len() > byte_limit {
        return b"Usize".to_vec();
    }
    if file
        .take((byte_limit - data.len()).saturating_add(1) as u64)
        .read_to_end(&mut data)
        .is_err()
    {
        return b"S".to_vec();
    }
    if data.len() > byte_limit {
        return b"Usize".to_vec();
    }
    let mut framed = vec![b'T'];
    framed.extend(data.into_iter().filter(|&b| b != 0));
    framed
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn classify_before_size_check() {
        let dir = std::env::temp_dir().join(format!("amateras-sniff-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let file = dir.join("task");
        fs::write(&file, b"\x7fELFdata").unwrap();
        assert_eq!(read_script(&file, 2), b"S");
        fs::write(&file, b"#!\0ok").unwrap();
        assert_eq!(read_script(&file, 5), b"T#!ok");
        assert_eq!(read_script(&file, 4), b"Usize");
        assert_eq!(
            read_script(&dir.join("Library/CloudStorage/remote"), 10),
            b"Ucloud"
        );
        fs::remove_dir_all(dir).unwrap();
    }
}
