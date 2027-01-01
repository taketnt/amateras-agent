//! Single-range inline media from an already authorized workspace.
use std::{
    collections::BTreeMap,
    fmt::Write,
    io::{self, Read, Take},
};

#[derive(Debug, PartialEq, Eq)]
pub struct ResponseHead {
    pub status: u16,
    pub headers: BTreeMap<String, String>,
}

impl ResponseHead {
    pub fn unsatisfiable(size: u64) -> Self {
        Self {
            status: 416,
            headers: BTreeMap::from([("Content-Range".into(), format!("bytes */{size}"))]),
        }
    }
}

fn position(digits: &str) -> u64 {
    let digits = digits.trim_start_matches('0');
    if digits.len() > 19 {
        10_000_000_000_000_000_000
    } else {
        digits.parse().unwrap_or(0)
    }
}

/// A malformed or reversed range is ignored. A valid but unavailable span yields 416.
pub fn byte_range(header: Option<&str>, size: u64) -> Result<Option<(u64, u64)>, ResponseHead> {
    let Some((unit, span)) = header.and_then(|s| s.split_once('=')) else {
        return Ok(None);
    };
    let Some((left, right)) = span.split_once('-') else {
        return Ok(None);
    };
    let (left, right) = (left.trim(), right.trim());
    if !unit.trim().eq_ignore_ascii_case("bytes")
        || (left.is_empty() && right.is_empty())
        || !left
            .bytes()
            .chain(right.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return Ok(None);
    }
    if left.is_empty() {
        let suffix = position(right);
        if suffix == 0 || size == 0 {
            return Err(ResponseHead::unsatisfiable(size));
        }
        return Ok(Some((size.saturating_sub(suffix), size - 1)));
    }
    let first = position(left);
    let last = if right.is_empty() {
        u64::MAX
    } else {
        position(right)
    };
    if last < first {
        return Ok(None);
    }
    if first >= size {
        return Err(ResponseHead::unsatisfiable(size));
    }
    Ok(Some((first, last.min(size - 1))))
}

fn quoted_filename(target: &str) -> String {
    let mut result = String::new();
    let name = target
        .rsplit('/')
        .find(|s| !s.is_empty() && *s != ".")
        .unwrap_or_default();
    for b in name.bytes() {
        if b.is_ascii_alphanumeric() || b"_.-~".contains(&b) {
            result.push(b as char);
        } else {
            let _ = write!(result, "%{b:02X}");
        }
    }
    result
}

pub struct MediaResponse<R: Read> {
    pub head: ResponseHead,
    pub body: Option<Take<R>>,
}

/// The caller checks path permissions, size and media type. A slice is (offset, length).
pub fn remote_media_response<R: Read>(
    method: &str,
    header: Option<&str>,
    target: &str,
    size: u64,
    media_type: &str,
    stream_file: impl FnOnce(&str, Option<(u64, u64)>) -> io::Result<R>,
) -> io::Result<MediaResponse<R>> {
    if media_type.chars().any(char::is_control) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid media type",
        ));
    }
    let span = match byte_range(header, size) {
        Ok(span) => span,
        Err(head) => return Ok(MediaResponse { head, body: None }),
    };
    let length = span.map_or(size, |(start, end)| end - start + 1);
    let name = quoted_filename(target);
    let mut headers = BTreeMap::from([
        ("Accept-Ranges".into(), "bytes".into()),
        (
            "Content-Disposition".into(),
            format!("inline; filename*=UTF-8''{name}"),
        ),
        ("Content-Length".into(), length.to_string()),
        ("Content-Type".into(), media_type.to_owned()),
        ("X-Content-Type-Options".into(), "nosniff".into()),
    ]);
    let status = if let Some((start, end)) = span {
        headers.insert(
            "Content-Range".into(),
            format!("bytes {start}-{end}/{size}"),
        );
        206
    } else {
        200
    };
    let body = if method == "HEAD" || length == 0 {
        None
    } else {
        Some(stream_file(target, span.map(|(start, _)| (start, length)))?.take(length))
    };
    Ok(MediaResponse {
        head: ResponseHead { status, headers },
        body,
    })
}

crate::native::patterns::compiled!(
    SINGLE_RANGE_PATTERN,
    r#"(?i)^\s*bytes\s*=\s*(\d*)\s*-\s*(\d*)\s*$"#
);

pub const MAX_POSITION_DIGITS: usize = 19;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oversized_suffix_and_unsatisfiable_ranges() {
        let huge = "9".repeat(5000);
        assert_eq!(
            byte_range(Some(&format!("Bytes = -{huge}")), 10),
            Ok(Some((0, 9)))
        );
        assert_eq!(byte_range(Some("bytes=1-0"), 10), Ok(None));
        assert_eq!(byte_range(Some("bytes=1-2,4-5"), 10), Ok(None));
        for header in ["bytes=-0", "bytes=10-"] {
            assert_eq!(byte_range(Some(header), 10).unwrap_err().status, 416);
        }
    }

    #[test]
    fn head_never_opens_remote_stream_and_get_reads_only_approved_slice() -> io::Result<()> {
        let response = remote_media_response::<io::Empty>(
            "HEAD",
            Some("bytes=1-"),
            "a b",
            4,
            "video/mp4",
            |_, _| panic!(),
        )?;
        assert_eq!(response.head.headers["Content-Length"], "3");
        assert!(response.head.headers["Content-Disposition"].ends_with("a%20b"));
        let response = remote_media_response(
            "GET",
            Some("bytes=1-2"),
            "media",
            4,
            "video/mp4",
            |_, range| {
                assert_eq!(range, Some((1, 2)));
                Ok(&b"bcd"[..])
            },
        )?;
        let mut bytes = Vec::new();
        response.body.unwrap().read_to_end(&mut bytes)?;
        assert_eq!(bytes, b"bc");
        Ok(())
    }
}
