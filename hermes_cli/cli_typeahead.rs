//! Retain keys read during terminal probes. Replay is a decision only:
//! no shell, input submission, or terminal operation is started implicitly.
const LINE_MODE_LIMIT: usize = 1023;

fn probe_len(data: &[u8]) -> Option<usize> {
    if let Some(body) = data.strip_prefix(b"\x1b]11;") {
        let end = body.iter().position(|b| matches!(b, 7 | 27))?;
        let suffix = &body[end..];
        return if suffix.starts_with(b"\x07") {
            Some(5 + end + 1)
        } else if suffix.starts_with(b"\x1b\\") {
            Some(5 + end + 2)
        } else {
            None
        };
    }
    let body = data.strip_prefix(b"\x1b[?")?;
    let n = body
        .iter()
        .position(|b| !b.is_ascii_digit() && *b != b';')?;
    matches!(body[n], b'c' | b'S').then_some(3 + n + 1)
}

fn remove_replies(mut bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    while !bytes.is_empty() {
        if let Some(n) = probe_len(bytes) {
            bytes = &bytes[n..];
        } else {
            out.push(bytes[0]);
            bytes = &bytes[1..];
        }
    }
    out
}

pub fn one_finished_line(probed: &[Vec<u8>], waiting: &[u8]) -> Option<String> {
    let mut pieces = probed
        .iter()
        .map(|v| remove_replies(v))
        .chain(std::iter::once(waiting.to_vec()))
        .filter(|v| !v.is_empty());
    let bytes = pieces.next()?;
    if pieces.next().is_some() || bytes.len() > LINE_MODE_LIMIT {
        return None;
    }
    let (&last, body) = bytes.split_last()?;
    if !matches!(last, b'\n' | b'\r') {
        return None;
    }
    let line = std::str::from_utf8(body).ok()?;
    if line.contains(char::is_control)
        || line.trim().is_empty()
        || line.trim_start().starts_with('!')
    {
        return None;
    }
    Some(line.into())
}

fn escape_len(bytes: &[u8]) -> Option<usize> {
    if bytes.first() != Some(&27) {
        return None;
    }
    let command = *bytes.get(1)?;
    let body = &bytes[2..];
    match command {
        b']' | b'P' | b'X' | b'^' | b'_' => {
            let n = body
                .iter()
                .position(|b| matches!(b, 7 | 27 | 10 | 13))
                .unwrap_or(body.len());
            let end = &body[n..];
            if end.starts_with(b"\x07") {
                Some(n + 3)
            } else if end.starts_with(b"\x1b\\") {
                Some(n + 4)
            } else if command == b']' && (end.is_empty() || end == b"\x1b") {
                Some(bytes.len())
            } else {
                None
            }
        }
        b'[' => {
            let mut n = 0;
            while matches!(body.get(n), Some(0x30..=0x3f)) {
                n += 1;
            }
            while matches!(body.get(n), Some(0x20..=0x2f)) {
                n += 1;
            }
            match body.get(n) {
                None => Some(n + 2),
                Some(0x40..=0x7e) => Some(n + 3),
                _ => None,
            }
        }
        b'O' if matches!(
            body.first(),
            Some(b'A'..=b'D' | b'F' | b'H' | b'M' | b'P'..=b'S')
        ) =>
        {
            Some(3)
        }
        _ => None,
    }
}

pub fn draft(raw: &[u8]) -> String {
    let mut rest = raw;
    let mut clean = Vec::new();
    while !rest.is_empty() {
        if let Some(n) = escape_len(rest) {
            rest = &rest[n..];
        } else {
            clean.push(rest[0]);
            rest = &rest[1..];
        }
    }
    let mut text = String::new();
    for chunk in clean.utf8_chunks() {
        for key in chunk.valid().chars() {
            match key {
                '\u{7f}' | '\u{8}' => {
                    if !text.ends_with('\n') {
                        text.pop();
                    }
                }
                '\u{15}' => text.truncate(text.rfind('\n').map_or(0, |i| i + 1)),
                '\u{17}' => {
                    let trimmed = text.trim_end_matches(|c: char| c != '\n' && c.is_whitespace());
                    let kept = trimmed.trim_end_matches(|c: char| !c.is_whitespace());
                    text.truncate(kept.len());
                }
                '\r' | '\n' => text.push('\n'),
                '\t' => text.push('\t'),
                c if !c.is_control() => text.push(c),
                _ => {}
            }
        }
    }
    text.trim_matches('\n').to_owned()
}

#[derive(Debug, PartialEq, Eq)]
pub enum Replay {
    Finished(String),
    Draft(String),
}

#[derive(Default)]
pub struct Typeahead {
    kept: Vec<Vec<u8>>,
    draft_only: bool,
}

impl Typeahead {
    pub fn keep_typeahead(&mut self, raw: Vec<u8>) {
        self.kept.push(raw);
    }

    pub fn end_probe(
        &mut self,
        read: Vec<u8>,
        restore_line_mode: impl FnOnce() -> std::io::Result<()>,
        mut read_ready: impl FnMut() -> std::io::Result<Vec<u8>>,
    ) {
        let _ = restore_line_mode();
        self.keep_typeahead(read);
        while let Ok(piece) = read_ready() {
            if piece.is_empty() {
                break;
            }
            self.keep_typeahead(piece);
        }
    }

    pub fn keep_as_draft(&mut self) {
        self.draft_only = true;
    }

    pub fn ask_startup_question<T>(&mut self, ask: impl FnOnce() -> T) -> T {
        self.keep_as_draft();
        ask()
    }

    /// Call after raw mode is established and before the prompt's first read.
    pub fn replay_on_start(&mut self, running: bool, waiting: Option<&[u8]>) -> Option<Replay> {
        if !running {
            return None;
        }
        let waiting = waiting?;
        let kept = std::mem::take(&mut self.kept);
        if !self.draft_only {
            if let Some(line) = one_finished_line(&kept, waiting) {
                return Some(Replay::Finished(line));
            }
        }
        let mut all = kept.concat();
        all.extend_from_slice(waiting);
        let text = draft(&all);
        (!text.is_empty()).then_some(Replay::Draft(text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_unambiguous_non_shell_lines_are_finished() {
        let replies = vec![b"\x1b]11;rgb:0/0/0\x1b\\\x1b[?1;c\x1b[?2;0S".to_vec()];
        assert_eq!(
            one_finished_line(&replies, b"ok!\r").as_deref(),
            Some("ok!")
        );
        assert!(one_finished_line(&[], b" !cmd\n").is_none());
        assert!(one_finished_line(&[], b"one\ntwo\n").is_none());
        assert!(one_finished_line(&[], b"\xff\n").is_none());
        assert!(one_finished_line(&[], format!("{}\n", "a".repeat(1023)).as_bytes()).is_none());
        assert!(one_finished_line(&[b"a".to_vec()], b"b\n").is_none());
    }

    #[test]
    fn edits_and_split_utf8_remain_drafts() {
        assert_eq!(draft(b"one two  \x17x\x7fy\rabc\x15z\x1b[A"), "one y\nz");
        assert_eq!(draft(b"draft\x1b]11;unfinished"), "draft");
        let mut state = Typeahead::default();
        let bytes = "字\n".as_bytes();
        state.keep_typeahead(bytes[..1].to_vec());
        assert_eq!(state.replay_on_start(false, None), None);
        assert_eq!(
            state.replay_on_start(true, Some(&bytes[1..])),
            Some(Replay::Draft("字".into()))
        );
        state.ask_startup_question(|| ());
        assert_eq!(
            state.replay_on_start(true, Some(b"ok\n")),
            Some(Replay::Draft("ok".into()))
        );
    }
}
