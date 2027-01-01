//! Cap browser uploads before decoding JSON or parsing multipart fields.
use std::io::{self, Read};

const FRAMING: usize = 64 * 1024;
pub const WEBAPP_ATTACHMENT_MAX_BYTES: usize = 16 * 1024 * 1024;
pub const CHAT_FILE_BODY_MAX_BYTES: usize = WEBAPP_ATTACHMENT_MAX_BYTES + FRAMING;
pub const CHAT_IMAGE_MAX_BYTES: usize = 25 * 1024 * 1024;
pub const CHAT_IMAGE_BODY_MAX_BYTES: usize = 4 * CHAT_IMAGE_MAX_BYTES.div_ceil(3) + FRAMING;
pub const CHAT_MEDIA_MAX_BYTES: usize = 64 * 1024 * 1024;
pub const CHAT_MEDIA_BODY_MAX_BYTES: usize = 4 * CHAT_MEDIA_MAX_BYTES.div_ceil(3) + FRAMING;

pub fn declares_more_than(header: &str, limit: usize) -> bool {
    let digits = header.trim_start_matches('0');
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let max = limit.to_string();
    digits.len() > max.len() || (digits.len() == max.len() && digits > max.as_str())
}

pub fn body_limit(
    browser_files: bool,
    scope: &str,
    method: &str,
    path: &str,
    root: &str,
) -> Option<usize> {
    if !browser_files || scope != "http" || method != "POST" {
        return None;
    }
    let route = path
        .strip_prefix(root)
        .filter(|s| s.starts_with('/'))
        .unwrap_or(path);
    match route {
        "/api/chat/file-upload" => Some(CHAT_FILE_BODY_MAX_BYTES),
        "/api/chat/image-upload" => Some(CHAT_IMAGE_BODY_MAX_BYTES),
        "/api/chat/media-upload" => Some(CHAT_MEDIA_BODY_MAX_BYTES),
        _ => None,
    }
}

pub fn multipart_upload_route<T>(
    content_type: &str,
    multipart: impl FnOnce() -> T,
    json: impl FnOnce() -> T,
) -> T {
    if content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .eq_ignore_ascii_case("multipart/form-data")
    {
        multipart()
    } else {
        json()
    }
}

struct Limited<R> {
    input: R,
    left: usize,
    exceeded: bool,
}

impl<R: Read> Read for Limited<R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.exceeded {
            return Err(io::Error::other("upload request too large"));
        }
        let capacity = out.len().min(self.left.saturating_add(1));
        let n = self.input.read(&mut out[..capacity])?;
        if n > self.left {
            self.exceeded = true;
            return Err(io::Error::other("upload request too large"));
        }
        self.left -= n;
        Ok(n)
    }
}

/// Return 413 after parser cleanup even if the parser mapped its read error to 400.
/// The host sends a response only after this call returns.
pub fn limited_upload<T>(
    input: impl Read,
    content_length: &str,
    limit: usize,
    parse: impl FnOnce(&mut dyn Read) -> Result<T, u16>,
) -> Result<T, u16> {
    if declares_more_than(content_length, limit) {
        return Err(413);
    }
    let mut reader = Limited {
        input,
        left: limit,
        exceeded: false,
    };
    let result = parse(&mut reader);
    if reader.exceeded {
        Err(413)
    } else {
        result
    }
}

pub struct UploadPart<F> {
    pub name: String,
    /// None designates a non-file form field.
    pub file: Option<F>,
    pub bytes: usize,
}

#[derive(Clone, Copy)]
pub struct ParserLimits {
    pub spool_after: usize,
    pub max_files: usize,
    pub max_fields: usize,
}

/// Parser-owned spool files must close on drop, including error and disconnect paths.
pub fn streamed_upload<F, T>(
    input: impl Read,
    content_length: &str,
    max_bytes: usize,
    parse: impl FnOnce(&mut dyn Read, ParserLimits) -> io::Result<Vec<UploadPart<F>>>,
    handle: impl FnOnce(&mut F) -> Result<T, u16>,
) -> Result<T, u16> {
    let limits = ParserLimits {
        spool_after: 1024 * 1024,
        max_files: 1,
        max_fields: 0,
    };
    let mut parts = limited_upload(
        input,
        content_length,
        max_bytes.saturating_add(FRAMING),
        |reader| parse(reader, limits).map_err(|_| 400u16),
    )?;
    let [part] = parts.as_mut_slice() else {
        return Err(400);
    };
    if part.name != "file" || part.file.is_none() {
        return Err(400);
    }
    if part.bytes > max_bytes {
        return Err(413);
    }
    handle(part.file.as_mut().ok_or(400u16)?)
}

pub const FRAMING_MAX_BYTES: usize = 64 * 1024;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Scope {
        app,
        path => "",
        root_path => "",
    }
}

crate::native::inputs::required! {
    Message {
        type_field ["type"],
    }
    Scope {
        method,
        type_field ["type"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Form {
        file,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declared_and_streamed_excess_both_return_413() {
        assert!(declares_more_than(&"9".repeat(5000), 10));
        assert!(!declares_more_than("00010", 10));
        assert_eq!(
            limited_upload::<()>(io::empty(), "11", 10, |_| panic!()),
            Err(413)
        );
        let result = limited_upload(&b"abc"[..], "", 2, |input| {
            input.read_to_end(&mut Vec::new()).map_err(|_| 400u16)
        });
        assert_eq!(result, Err(413));
        assert_eq!(
            body_limit(true, "http", "POST", "/ui/api/chat/image-upload", "/ui"),
            Some(CHAT_IMAGE_BODY_MAX_BYTES)
        );
        assert_eq!(
            body_limit(false, "http", "POST", "/api/chat/file-upload", ""),
            None
        );
    }

    #[test]
    fn multipart_requires_exactly_one_bounded_file() {
        for (size, expected) in [(3, Ok(())), (4, Err(413))] {
            let result = streamed_upload(
                io::empty(),
                "",
                3,
                |_, limits| {
                    assert_eq!(limits.max_fields, 0);
                    Ok(vec![UploadPart {
                        name: "file".into(),
                        file: Some(()),
                        bytes: size,
                    }])
                },
                |_| Ok(()),
            );
            assert_eq!(result, expected);
        }
    }
}
