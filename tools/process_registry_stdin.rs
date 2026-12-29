//! Model the terminal's pending canonical line without issuing any system call.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InputKind {
    Unavailable,
    Detached,
    Pipe,
    Pty,
    Closed,
}
pub fn already_exited_error() -> &'static str {
    "Process has already finished"
}
pub fn stdin_unavailable_error(kind: InputKind) -> &'static str {
    match kind {
        InputKind::Detached => "Recovered or remote process has no live stdin",
        InputKind::Closed => "Process stdin is closed",
        _ => "Process has no stdin. Use a process with an explicitly authorized input channel.",
    }
}
#[derive(Clone, Copy, Debug, Default)]
pub struct LineAttrs {
    pub canonical: bool,
    pub extended: bool,
    pub signals: bool,
    pub no_flush: bool,
    pub flow: bool,
    pub strip: bool,
    pub ignore_cr: bool,
    pub cr_to_nl: bool,
    pub nl_to_cr: bool,
    pub utf8: bool,
    pub linux: bool,
    /// Disabled controls use zero, matching POSIX VDISABLE on the supported hosts.
    pub eof: u8,
    pub eol: u8,
    pub eol2: u8,
    pub erase: u8,
    pub kill: u8,
    pub word_erase: u8,
    pub literal_next: u8,
    pub intr: u8,
    pub quit: u8,
    pub suspend: u8,
    pub start: u8,
    pub stop: u8,
}
#[derive(Default)]
pub struct PtyInput {
    line: Vec<u8>,
    literal: bool,
    unknown: bool,
}
impl PtyInput {
    fn reset(&mut self) {
        self.line.fill(0);
        self.line.clear();
        self.literal = false;
        self.unknown = false;
    }
    fn erase(&mut self, utf8: bool) {
        while utf8 && self.line.last().is_some_and(|c| c & 0xc0 == 0x80) {
            self.line.pop();
        }
        self.line.pop();
    }
    fn erase_word(&mut self, attrs: &LineAttrs) {
        if !attrs.linux {
            while self.line.last().is_some_and(|c| b" \t".contains(c)) {
                self.line.pop();
            }
            while self.line.last().is_some_and(|c| !b" \t".contains(c)) {
                self.line.pop();
            }
            return;
        }
        let mut seen = false;
        while !self.line.is_empty() {
            let mut j = self.line.len() - 1;
            while attrs.utf8 && j > 0 && self.line[j] & 0xc0 == 0x80 {
                j -= 1
            }
            let c = self.line[j];
            if attrs.utf8 && c & 0xc0 == 0x80 {
                return;
            }
            if c.is_ascii_alphanumeric() || c == b'_' || (c >= 0xc0 && !matches!(c, 0xd7 | 0xf7)) {
                seen = true
            } else if seen {
                return;
            }
            self.line.truncate(j)
        }
    }
    pub fn record_write(&mut self, raw: &[u8], attrs: Option<&LineAttrs>) {
        if raw.is_empty() {
            return;
        }
        let Some(a) = attrs else {
            self.reset();
            self.unknown = true;
            return;
        };
        if !a.canonical {
            self.reset();
            return;
        }
        if self.unknown {
            return;
        }
        for &byte in raw {
            let mut c = if a.strip { byte & 0x7f } else { byte };
            if self.literal {
                self.literal = false;
                self.line.push(c);
                continue;
            }
            if c == 13 && a.ignore_cr {
                continue;
            }
            c = match c {
                13 if a.cr_to_nl => 10,
                10 if a.nl_to_cr => 13,
                _ => c,
            };
            let control = |value: u8| value != 0 && value == c;
            if a.flow && (control(a.start) || control(a.stop)) {
                continue;
            }
            if a.signals && (control(a.intr) || control(a.quit) || control(a.suspend)) {
                if !a.no_flush {
                    self.reset()
                }
            } else if a.extended && control(a.literal_next) {
                self.literal = true
            } else if a.extended && control(a.word_erase) {
                self.erase_word(a)
            } else if control(a.erase) {
                self.erase(a.utf8)
            } else if c == 10
                || control(a.kill)
                || control(a.eof)
                || control(a.eol)
                || (a.extended && control(a.eol2))
            {
                self.reset()
            } else {
                self.line.push(c)
            }
            if self.line.len() > 65536 {
                self.reset();
                self.unknown = true;
                return;
            }
        }
    }
    pub fn eofs_needed(&self, attrs: Option<&LineAttrs>) -> u8 {
        if self.unknown || !attrs.is_some_and(|a| a.canonical) {
            1
        } else if self.literal {
            3
        } else if !self.line.is_empty() {
            2
        } else {
            1
        }
    }
}
impl Drop for PtyInput {
    fn drop(&mut self) {
        self.reset()
    }
}
pub fn submit_bytes(data: &[u8], kind: InputKind, windows: bool) -> Vec<u8> {
    let mut out = data.to_vec();
    let ending: &[u8] = match (kind, windows) {
        (InputKind::Pty, true) => b"\r\n",
        (InputKind::Pty, false) => b"\r",
        _ => b"\n",
    };
    out.extend_from_slice(ending);
    out
}
