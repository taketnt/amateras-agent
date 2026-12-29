//! Word spans are offsets in the original UTF-8 segment.
use super::parser_budget::{parser_budget, scan_shell, Kind, Scan};
#[derive(Debug, Clone, Eq, PartialEq)]
pub struct Token {
    pub value: String,
    pub start: usize,
    pub end: usize,
    pub inert: bool,
}
pub fn shell_tokens_with_spans(segment: &str, start: usize) -> Scan<Vec<Token>> {
    let mut tokens = Vec::new();
    let mut word = None;
    let mut value = String::new();
    let mut end = segment.len();
    let flush =
        |tokens: &mut Vec<Token>, word: &mut Option<usize>, value: &mut String, end: usize| {
            if let Some(start) = word.take() {
                let raw = &segment[start..end];
                let inert = (raw.starts_with('\'') || raw.contains("='")) && raw.ends_with('\'');
                tokens.push(Token {
                    value: std::mem::take(value),
                    start,
                    end,
                    inert,
                });
            }
        };
    scan_shell(segment, start, &mut parser_budget(segment), |e| {
        let raw = &segment[e.start..e.end];
        if e.depth == 0 && e.quote.is_none() {
            if e.kind == Kind::Comment || matches!(raw, ";" | "|" | "&" | "\n" | ")") {
                end = e.start;
                return Ok(false);
            }
            if e.kind == Kind::Char && raw.trim().is_empty() {
                flush(&mut tokens, &mut word, &mut value, e.start);
                return Ok(true);
            }
        }
        word.get_or_insert(e.start);
        match e.kind {
            Kind::Quote if e.depth == 0 => (),
            Kind::Escape if e.depth == 0 => {
                if raw != "\\\n" {
                    value.push_str(&raw[1..]);
                }
            }
            Kind::Ansi => value.push_str(&super::ansi_c::decode(&raw[2..raw.len() - 1])?),
            _ => value.push_str(raw),
        }
        Ok(true)
    })?;
    flush(&mut tokens, &mut word, &mut value, end);
    Ok(tokens)
}
