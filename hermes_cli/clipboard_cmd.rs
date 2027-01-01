//! Device-local clipboard extraction. The caller supplies an approved local reader.
use crate::utils::files::mkstemp_beside;
use serde_json::{json, Value};
use std::io::{self, Write};
use std::path::Path;

pub const EXIT_OK: i32 = 0;
pub const EXIT_NO_IMAGE: i32 = 1;
pub const EXIT_NO_TOOL: i32 = 3;
pub const EXIT_WRITE_FAILED: i32 = 4;

pub fn mime(head: &[u8]) -> &'static str {
    if head.starts_with(b"RIFF") && head.get(8..12) == Some(&b"WEBP"[..]) {
        return "image/webp";
    }
    let signatures: &[(&[u8], &str)] = &[
        (b"\x89PNG\r\n\x1a\n", "image/png"),
        (b"\xff\xd8\xff", "image/jpeg"),
        (b"GIF8", "image/gif"),
        (b"BM", "image/bmp"),
        (b"II*\0", "image/tiff"),
        (b"MM\0*", "image/tiff"),
    ];
    signatures
        .iter()
        .find_map(|(sig, mime)| head.starts_with(sig).then_some(*mime))
        .unwrap_or("application/octet-stream")
}

pub enum Clipboard {
    Image(Vec<u8>),
    Empty,
    NoTool(Vec<String>),
}

pub trait LocalClipboard {
    fn authorize(&self, dest: &Path) -> bool;
    fn read_image(&self) -> io::Result<Clipboard>;
}

fn extract(dest: &Path, host: &impl LocalClipboard) -> io::Result<(i32, Value)> {
    if !host.authorize(dest) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let parent = dest.parent().ok_or(io::ErrorKind::InvalidInput)?;
    std::fs::create_dir_all(parent)?;
    let existing = match dest.symlink_metadata() {
        Ok(m) if !m.is_file() || m.permissions().readonly() => {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(m) => {
            std::fs::OpenOptions::new().write(true).open(dest)?;
            Some(m.permissions())
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    let (mut file, tmp) = mkstemp_beside(dest, ".amateras-clipboard-", ".tmp")?;
    let result = (|| {
        let bytes = match host.read_image()? {
            Clipboard::Image(bytes) if !bytes.is_empty() => bytes,
            Clipboard::NoTool(tools) => {
                let message = format!(
                    "no clipboard tool found; install one of: {}",
                    tools.join(", ")
                );
                return Ok((
                    EXIT_NO_TOOL,
                    json!({"ok":false,"reason":"no_tool","tools":tools,"message":message}),
                ));
            }
            _ => {
                return Ok((
                    EXIT_NO_IMAGE,
                    json!({"ok":false,"reason":"no_image","message":"the clipboard holds no image"}),
                ))
            }
        };
        file.write_all(&bytes)?;
        if let Some(mode) = existing {
            file.set_permissions(mode)?;
        }
        file.sync_all()?;
        drop(file);
        std::fs::rename(&tmp, dest)?;
        Ok((
            EXIT_OK,
            json!({"ok":true,"path":dest.to_string_lossy(),"mime":mime(&bytes),"bytes":bytes.len()}),
        ))
    })();
    if !matches!(&result, Ok((EXIT_OK, _))) {
        let _ = std::fs::remove_file(tmp);
    }
    result
}

pub fn extract_clipboard_image(dest: &Path, host: &impl LocalClipboard) -> (i32, Value) {
    let path = match dest.strip_prefix("~") {
        Ok(rel) => std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
            .map(|home| Path::new(&home).join(rel))
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound)),
        Err(_) => std::path::absolute(dest),
    };
    let display = path.as_deref().unwrap_or(dest).display().to_string();
    path.and_then(|p| extract(&p, host)).unwrap_or_else(|e| {
        (EXIT_WRITE_FAILED, json!({"ok":false,"reason":"write_failed","message":format!("cannot write {display}: {e}")}))
    })
}

pub fn cmd_clipboard(dest: &Path, json_output: bool, host: &impl LocalClipboard) -> i32 {
    let (code, reply) = extract_clipboard_image(dest, host);
    if json_output {
        println!("{reply}");
    } else if code == EXIT_OK {
        println!("{}", reply["path"].as_str().unwrap_or_default());
    } else {
        eprintln!("{}", reply["message"].as_str().unwrap_or_default());
    }
    code
}

crate::native::inputs::required! {
    Reply {
        message,
        ok,
        path,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Local(bool);
    impl LocalClipboard for Local {
        fn authorize(&self, _: &Path) -> bool {
            true
        }
        fn read_image(&self) -> io::Result<Clipboard> {
            Ok(if self.0 {
                Clipboard::Image(b"GIF89a".to_vec())
            } else {
                Clipboard::Empty
            })
        }
    }

    #[test]
    fn image_type_and_atomic_replacement() {
        assert_eq!(mime(b"RIFF1234WEBP"), "image/webp");
        assert_eq!(mime(b"RIFF"), "application/octet-stream");
        let dir = std::env::temp_dir().join(format!("amateras-clipboard-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("copied");
        std::fs::write(&path, b"old").unwrap();
        assert_eq!(
            extract_clipboard_image(&path, &Local(false)).0,
            EXIT_NO_IMAGE
        );
        assert_eq!(std::fs::read(&path).unwrap(), b"old");
        let (code, reply) = extract_clipboard_image(&path, &Local(true));
        assert_eq!(code, EXIT_OK);
        assert_eq!(reply["mime"], "image/gif");
        assert_eq!(std::fs::read(&path).unwrap(), b"GIF89a");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
