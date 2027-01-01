use std::{
    io,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
pub const MAX_READ_BYTES: usize = 1_048_576;
pub enum Chunk {
    Pending,
    End,
    Data(Vec<u8>),
}
/// A host poll must return within the requested duration and honor the chunk limit.
pub trait Input {
    fn terminal(&self) -> bool;
    fn enter_unbuffered(&mut self) -> io::Result<()>;
    fn restore_terminal(&mut self);
    fn poll(&mut self, timeout: Duration, limit: usize) -> io::Result<Chunk>;
}
struct Modes<'a> {
    input: &'a mut dyn Input,
    raw: bool,
}
impl Drop for Modes<'_> {
    fn drop(&mut self) {
        if self.raw {
            self.input.restore_terminal();
        }
    }
}
pub fn read_input(
    input: Option<&mut dyn Input>,
    raw: bool,
    max: usize,
    interrupted: &AtomicBool,
) -> io::Result<String> {
    if !(1..=MAX_READ_BYTES).contains(&max) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "input limit must be 1..=1048576 bytes",
        ));
    }
    let Some(input) = input else {
        return Ok(String::new());
    };
    let terminal = input.terminal();
    let raw = raw && terminal;
    if interrupted.load(Ordering::Acquire) {
        return Ok(String::new());
    }
    let guard = Modes { input, raw };
    if raw {
        guard.input.enter_unbuffered()?;
    }
    let mut data = Vec::new();
    loop {
        if interrupted.load(Ordering::Acquire) {
            return Ok(String::new());
        }
        let want = if terminal {
            65536
        } else {
            65536.min(max + 1 - data.len())
        };
        let chunk = guard.input.poll(Duration::from_millis(100), want);
        if interrupted.load(Ordering::Acquire) {
            return Ok(String::new());
        }
        match chunk? {
            Chunk::Pending => continue,
            Chunk::End => break,
            Chunk::Data(bytes) => {
                if bytes.is_empty() {
                    break;
                }
                let end = if raw {
                    bytes.iter().position(|b| *b == 4)
                } else {
                    None
                };
                let n = end.unwrap_or(bytes.len()).min(max + 1 - data.len());
                data.extend_from_slice(&bytes[..n]);
                if end.is_some() || !terminal && data.len() > max {
                    break;
                }
            }
        }
    }
    if interrupted.load(Ordering::Acquire) {
        return Ok(String::new());
    }
    if data.len() > max {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Input is longer than {max} bytes"),
        ));
    }
    if terminal {
        Ok(String::from_utf8_lossy(&data).replace('\r', "\n"))
    } else {
        String::from_utf8(data).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
    }
}
pub fn is_web_page(url: &str) -> bool {
    !url.chars()
        .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
        && crate::utils::url_safety::http_url_syntax_error(url).is_none()
        && url
            .split_once("://")
            .is_some_and(|(_, s)| !s.split(['/', '?', '#']).next().unwrap_or("").contains('@'))
}
pub fn open_browser(
    url: &str,
    remote: bool,
    graphical: bool,
    approved_open: impl FnOnce(&str) -> io::Result<bool>,
) -> bool {
    !remote && graphical && is_web_page(url) && approved_open(url).unwrap_or(false)
}
pub const POLL_SECS: f64 = 0.1;
pub const CHUNK_BYTES: usize = 65536;

#[cfg(test)]
mod tests {
    use super::*;
    struct Mock {
        data: Vec<u8>,
        restored: bool,
    }
    impl Input for Mock {
        fn terminal(&self) -> bool {
            true
        }
        fn enter_unbuffered(&mut self) -> io::Result<()> {
            Ok(())
        }
        fn restore_terminal(&mut self) {
            self.restored = true;
        }
        fn poll(&mut self, _: Duration, _: usize) -> io::Result<Chunk> {
            Ok(Chunk::Data(std::mem::take(&mut self.data)))
        }
    }
    #[test]
    fn raw_end_and_restore() {
        let mut input = Mock {
            data: b"a\r\x04more".into(),
            restored: false,
        };
        assert_eq!(
            read_input(Some(&mut input), true, 2, &AtomicBool::new(false)).unwrap(),
            "a\n"
        );
        assert!(input.restored);
    }
}
