//! Stateful PTY query decoder. The caller owns the authenticated PTY and its reply path.
pub struct PtyQueryResponder {
    pending: Vec<u8>,
    dimensions: Vec<u8>,
}
impl Default for PtyQueryResponder {
    fn default() -> Self {
        Self::new(24, 80)
    }
}
impl PtyQueryResponder {
    pub fn new(rows: u16, cols: u16) -> Self {
        Self {
            pending: Vec::with_capacity(15),
            dimensions: format!("\x1b[8;{rows};{cols}t").into_bytes(),
        }
    }
    pub fn process(&mut self, data: &[u8]) -> (Vec<u8>, Vec<u8>) {
        let mut output = Vec::with_capacity(data.len());
        let mut responses = Vec::new();
        let pending = &mut self.pending;
        for &byte in data {
            if pending.is_empty() && byte != 0x1b {
                output.push(byte);
                continue;
            }
            if byte == 0x1b {
                output.append(pending);
            }
            pending.push(byte);
            if pending.len() == 1
                || pending.as_slice() == b"\x1b["
                || (pending[1] == b'[' && !(0x40..=0x7e).contains(&byte) && pending.len() < 15)
            {
                continue;
            }
            match pending.as_slice() {
                b"\x1b[5n" => responses.extend_from_slice(b"\x1b[0n"),
                b"\x1b[18t" => responses.extend_from_slice(&self.dimensions),
                b"\x1b[6n" => responses.extend_from_slice(b"\x1b[1;1R"),
                seq => {
                    let mode = seq
                        .strip_prefix(b"\x1b[?")
                        .and_then(|v| v.strip_suffix(b"$p"));
                    if let Some(m) = mode
                        .filter(|m| (1..=10).contains(&m.len()) && m.iter().all(u8::is_ascii_digit))
                    {
                        responses.extend_from_slice(b"\x1b[?");
                        responses.extend_from_slice(m);
                        responses.extend_from_slice(b";0$y");
                    } else {
                        output.extend_from_slice(seq);
                    }
                }
            }
            pending.clear();
        }
        (output, responses)
    }
    pub fn flush(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.pending)
    }
}

pub const MAX_MODE_DIGITS: usize = 10;
