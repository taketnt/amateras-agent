//! Preserve physical line breaks outside quoted text and inside nested command bodies.
use super::parser_budget::{parser_budget, scan_shell, Inconclusive, Kind, Scan};
pub fn mask_quoted_newlines(command: &str) -> Scan<String> {
    let mut bytes = command.as_bytes().to_vec();
    scan_shell(command, 0, &mut parser_budget(command), |e| {
        if e.kind == Kind::Char && e.quote.is_some() && matches!(bytes[e.start], b'\n' | b'\r') {
            bytes[e.start] = b' ';
        }
        Ok(true)
    })?;
    String::from_utf8(bytes).map_err(|_| Inconclusive::InvalidOffset)
}
