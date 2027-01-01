pub fn sanitize_filename(raw: &str) -> String {
    let name = raw.trim().rsplit(['/', '\\']).next().unwrap_or("");
    let mut out = String::new();
    let mut previous = false;
    for c in name.chars() {
        if c.is_control() {
            if !previous {
                out.push('_')
            }
        } else {
            out.push(c)
        }
        previous = c.is_control()
    }
    let out = out.trim().trim_matches('.');
    if out.is_empty() {
        "pasted-image".into()
    } else {
        out.into()
    }
}
pub fn extension(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        return Some(".webp");
    }
    for (sig, ext) in [
        (b"\x89PNG\r\n\x1a\n".as_slice(), ".png"),
        (b"\xff\xd8\xff", ".jpg"),
        (b"GIF87a", ".gif"),
        (b"GIF89a", ".gif"),
        (b"BM", ".bmp"),
    ] {
        if bytes.starts_with(sig) {
            return Some(ext);
        }
    }
    None
}

pub fn matches_chat_image_allowed_extensions(value: &str) -> bool {
    matches!(value, ".png" | ".jpg" | ".jpeg" | ".gif" | ".webp" | ".bmp")
}

pub const HEIF_MAX_DECODE_PIXELS: usize = 100_000_000;
pub const HEIF_MAX_EDGE: usize = 2048;
