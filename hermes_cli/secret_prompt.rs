//! Input from a terminal with echo already disabled. The host owns the raw-mode guard.
use super::cli_output::Terminal;
use std::io::{self, Write};

#[derive(Clone, Copy)]
pub enum Keyboard {
    Posix,
    Windows,
}

fn next_key(keys: &mut impl Iterator<Item = io::Result<char>>) -> io::Result<char> {
    keys.next()
        .unwrap_or_else(|| Err(io::ErrorKind::UnexpectedEof.into()))
}

fn read_key(
    keyboard: Keyboard,
    keys: &mut impl Iterator<Item = io::Result<char>>,
) -> io::Result<char> {
    loop {
        let ch = next_key(keys)?;
        if matches!(keyboard, Keyboard::Windows) {
            if matches!(ch, '\0' | '\u{e0}') {
                next_key(keys)?;
                continue;
            }
            if ch == '\x1b' {
                continue;
            }
            return Ok(ch);
        }
        if ch != '\x1b' {
            return Ok(ch);
        }
        let mut follow = next_key(keys)?;
        while follow == '\x1b' {
            follow = next_key(keys)?;
        }
        match follow {
            '[' => {
                let mut tail = next_key(keys)?;
                if tail == '[' {
                    tail = next_key(keys)?;
                }
                while (' '..='?').contains(&tail) {
                    tail = next_key(keys)?;
                }
                if !('@'..='~').contains(&tail) {
                    return Ok(tail);
                }
            }
            'O' => {
                let tail = next_key(keys)?;
                if !(' '..='~').contains(&tail) {
                    return Ok(tail);
                }
            }
            _ => return Ok(follow),
        }
    }
}

pub fn collect_masked_input(
    keyboard: Keyboard,
    keys: &mut impl Iterator<Item = io::Result<char>>,
    output: &mut impl Write,
    prompt: &str,
    mask: &str,
) -> io::Result<String> {
    output.write_all(prompt.as_bytes())?;
    output.flush()?;
    let mut value = String::new();
    loop {
        let key = read_key(keyboard, keys);
        match key {
            Ok('\r' | '\n') => {
                output.write_all(b"\r\n")?;
                output.flush()?;
                return Ok(value);
            }
            Ok('\x03' | '\x04' | '\x1a') | Err(_) => {
                output.write_all(b"\r\n")?;
                output.flush()?;
                return Err(match key {
                    Ok('\x03') => io::ErrorKind::Interrupted.into(),
                    Err(e) => e,
                    _ => io::ErrorKind::UnexpectedEof.into(),
                });
            }
            Ok('\x08' | '\x7f') => {
                if value.pop().is_some() {
                    output.write_all(b"\x08 \x08")?;
                }
            }
            Ok('\x1b') => continue,
            Ok(c) => {
                value.push(c);
                output.write_all(mask.as_bytes())?;
            }
        }
        output.flush()?;
    }
}

pub struct MaskedTerminal<I, W> {
    pub keys: I,
    pub output: W,
    pub keyboard: Keyboard,
}

impl<I: Iterator<Item = io::Result<char>>, W: Write> Terminal for MaskedTerminal<I, W> {
    fn masked(&mut self, prompt: &str) -> io::Result<String> {
        collect_masked_input(self.keyboard, &mut self.keys, &mut self.output, prompt, "*")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrows_are_not_credentials() {
        let mut terminal = MaskedTerminal {
            keyboard: Keyboard::Posix,
            keys: "a\x1b[1;2Cz\x7f東\n".chars().map(Ok),
            output: Vec::new(),
        };
        assert_eq!(terminal.masked("> ").unwrap(), "a東");
        assert_eq!(terminal.output, b"> **\x08 \x08*\r\n");
    }

    #[test]
    fn incomplete_escape_preserves_interrupt() {
        let mut keys = "\x1b[2\x03".chars().map(Ok);
        let result = collect_masked_input(Keyboard::Posix, &mut keys, &mut Vec::new(), "", "*");
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::Interrupted);
    }
}
