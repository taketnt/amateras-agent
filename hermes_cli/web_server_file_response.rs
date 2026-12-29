//! Stream a profile-authorized descriptor. No response path is ever reopened.
use super::web_server_remote_media::{byte_range, ResponseHead};
use std::{
    collections::BTreeMap,
    fs::File,
    io::{self, Read, Seek, SeekFrom, Write},
};

pub struct OpenedFileResponse {
    pub media_type: String,
    pub range: Option<String>,
    pub head_only: bool,
}

pub trait ResponseSink: Write {
    fn start(&mut self, head: ResponseHead) -> io::Result<()>;
    fn finish(&mut self) -> io::Result<()>;
}

fn ranges(header: &str, size: u64) -> Result<Vec<(u64, u64)>, ResponseHead> {
    let bad = || ResponseHead {
        status: 400,
        headers: BTreeMap::new(),
    };
    let (unit, values) = header.split_once('=').ok_or_else(bad)?;
    if !unit.trim().eq_ignore_ascii_case("bytes") {
        return Err(bad());
    }
    let mut spans = Vec::new();
    for item in values.split(',') {
        if spans.len() >= 128 {
            return Err(bad());
        }
        let range = byte_range(Some(&format!("bytes={item}")), size)?.ok_or_else(bad)?;
        spans.push(range);
    }
    spans.sort_unstable();
    let mut merged: Vec<(u64, u64)> = Vec::new();
    for (start, end) in spans {
        if let Some(last) = merged.last_mut() {
            if start <= last.1.saturating_add(1) {
                last.1 = last.1.max(end);
                continue;
            }
        }
        merged.push((start, end));
    }
    Ok(merged)
}

fn send_range(file: &mut File, sink: &mut impl Write, start: u64, length: u64) -> io::Result<()> {
    file.seek(SeekFrom::Start(start))?;
    let mut buffer = [0; 64 * 1024];
    let mut remaining = length;
    while remaining != 0 {
        let count = remaining.min(buffer.len() as u64) as usize;
        let read = file.read(&mut buffer[..count])?;
        if read == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "pinned file shortened",
            ));
        }
        sink.write_all(&buffer[..read])?;
        remaining -= read as u64;
    }
    Ok(())
}

impl OpenedFileResponse {
    /// The opener validates the file ticket under its profile lease, releases that
    /// lease, and returns only the descriptor. Supply fresh OS bytes for multipart.
    pub fn dispatch(
        &self,
        opener: impl FnOnce() -> io::Result<File>,
        random: impl FnOnce() -> io::Result<[u8; 13]>,
        sink: &mut impl ResponseSink,
    ) -> io::Result<()> {
        let mut file = opener()?;
        let stat = file.metadata()?;
        if !stat.is_file() || self.media_type.chars().any(char::is_control) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid file response",
            ));
        }
        let size = stat.len();
        let spans = match self.range.as_deref() {
            None => Vec::new(),
            Some(value) => match ranges(value, size) {
                Ok(spans) => spans,
                Err(head) => {
                    sink.start(head)?;
                    return sink.finish();
                }
            },
        };
        let mut headers = BTreeMap::from([
            ("Accept-Ranges".to_owned(), "bytes".to_owned()),
            ("Content-Type".to_owned(), self.media_type.clone()),
        ]);
        if spans.len() <= 1 {
            let (status, start, length) = if let Some(&(start, end)) = spans.first() {
                headers.insert(
                    "Content-Range".into(),
                    format!("bytes {start}-{end}/{size}"),
                );
                (206, start, end - start + 1)
            } else {
                (200, 0, size)
            };
            headers.insert("Content-Length".into(), length.to_string());
            sink.start(ResponseHead { status, headers })?;
            if !self.head_only && length > 0 {
                send_range(&mut file, sink, start, length)?;
            }
        } else {
            #[allow(clippy::format_collect)]
            let boundary: String = random()?.iter().map(|v| format!("{v:02x}")).collect();
            let tail = format!("--{boundary}--");
            let mut total = tail.len() as u128;
            let mut parts = Vec::new();
            for (start, end) in spans {
                let prefix = format!(
                    "--{boundary}\r\nContent-Type: {}\r\nContent-Range: bytes {start}-{end}/{size}\r\n\r\n",
                    self.media_type
                );
                let length = end - start + 1;
                total += prefix.len() as u128 + u128::from(length) + 2;
                parts.push((prefix, start, length));
            }
            headers.insert("Content-Length".into(), total.to_string());
            headers.insert(
                "Content-Type".into(),
                format!("multipart/byteranges; boundary={boundary}"),
            );
            sink.start(ResponseHead {
                status: 206,
                headers,
            })?;
            if !self.head_only {
                for (prefix, start, length) in parts {
                    sink.write_all(prefix.as_bytes())?;
                    send_range(&mut file, sink, start, length)?;
                    sink.write_all(b"\r\n")?;
                }
                sink.write_all(tail.as_bytes())?;
            }
        }
        sink.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[derive(Default)]
    struct Sink(Option<ResponseHead>, Vec<u8>);
    impl Write for Sink {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.1.extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    impl ResponseSink for Sink {
        fn start(&mut self, head: ResponseHead) -> io::Result<()> {
            self.0 = Some(head);
            Ok(())
        }
        fn finish(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn multipart_has_exact_length_and_head_has_no_body() -> io::Result<()> {
        let dir = std::env::temp_dir().join(format!("amateras-file-range-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let path = dir.join("file");
        fs::write(&path, "abcdefghij")?;
        let mut response = OpenedFileResponse {
            media_type: "text/plain".into(),
            range: Some("bytes=0-1,8-".into()),
            head_only: false,
        };
        let mut sink = Sink::default();
        response.dispatch(|| File::open(&path), || Ok([1; 13]), &mut sink)?;
        let head = sink.0.unwrap();
        assert_eq!(head.status, 206);
        assert_eq!(head.headers["Content-Length"], sink.1.len().to_string());
        let body = String::from_utf8(sink.1).unwrap();
        assert!(body.contains("\r\nab\r\n") && body.contains("\r\nij\r\n"));
        response.head_only = true;
        let mut sink = Sink::default();
        response.dispatch(|| File::open(&path), || Ok([1; 13]), &mut sink)?;
        assert_eq!(sink.0, Some(head));
        assert!(sink.1.is_empty());
        fs::remove_dir_all(dir)
    }
}
