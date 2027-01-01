use super::as_read::{as_read, Hide};
pub const CONTEXT_CHARS: usize = 8192;
pub const LONG_RUN_CHARS: usize = 65536;
pub const SPILL_CAP_NOTICE: &str = "\n... [spill capped at 5,000,000 chars] ...\n";
pub const CUT_LINE_MARK: &str = "... [truncated]";
#[derive(Clone, Copy)]
pub enum Keep {
    Head,
    Tail,
}
fn offset(text: &str, at: usize) -> usize {
    text.char_indices().nth(at).map_or(text.len(), |(i, _)| i)
}
/// Compare independently masked halves with the complete, masked record. Positions count Unicode scalars.
pub fn clean_cut(
    text: &str,
    at: usize,
    hide: &Hide<'_>,
    keep: Keep,
) -> Result<usize, &'static str> {
    let len = text.chars().count();
    if at == 0 || at >= len {
        return Ok(at.min(len));
    }
    let whole = as_read(text, hide)?;
    let mut choices = vec![at];
    let sep = |c: char| c.is_whitespace() || ",;&{}()[]<>|".contains(c);
    match keep {
        Keep::Head => choices.extend(
            text[..offset(text, at)]
                .chars()
                .rev()
                .enumerate()
                .filter(|(_, c)| sep(*c))
                .map(|(i, _)| at - i)
                .take(24),
        ),
        Keep::Tail => choices.extend(
            text[offset(text, at)..]
                .chars()
                .enumerate()
                .filter(|(_, c)| sep(*c))
                .map(|(i, _)| at + i)
                .take(24),
        ),
    }
    for k in choices {
        let (left, right) = text.split_at(offset(text, k));
        let (Ok(mut head), Ok(tail)) = (as_read(left, hide), as_read(right, hide)) else {
            continue;
        };
        head.push_str(&tail);
        if head == whole {
            return Ok(k);
        }
    }
    Ok(match keep {
        Keep::Head => 0,
        Keep::Tail => len,
    })
}
pub fn hidden_head(text: &str, limit: usize, hide: &Hide<'_>) -> Result<String, &'static str> {
    let end = clean_cut(text, limit, hide, Keep::Head)?;
    as_read(&text[..offset(text, end)], hide)
}
pub fn hidden_tail(text: &str, limit: usize, hide: &Hide<'_>) -> Result<String, &'static str> {
    let start = clean_cut(
        text,
        text.chars().count().saturating_sub(limit),
        hide,
        Keep::Tail,
    )?;
    as_read(&text[offset(text, start)..], hide)
}
pub fn hidden_near(text: &str, _at: usize, hide: &Hide<'_>) -> Result<bool, &'static str> {
    Ok(as_read(text, hide)? != text)
}
pub fn join_cut(
    head: &str,
    notice: &str,
    tail: &str,
    _secret: bool,
    hide: &Hide<'_>,
) -> Result<String, &'static str> {
    as_read(
        &format!("{}{}{}", as_read(head, hide)?, notice, as_read(tail, hide)?),
        hide,
    )
}
pub fn seal(
    before: &str,
    shown: &str,
    after: &str,
    hide: &Hide<'_>,
) -> Result<String, &'static str> {
    let text = format!("{before}{shown}{after}");
    let left = before.chars().count();
    let start = offset(&text, clean_cut(&text, left, hide, Keep::Tail)?);
    let end = offset(
        &text,
        clean_cut(&text, left + shown.chars().count(), hide, Keep::Head)?,
    );
    if start >= end {
        return Ok(String::new());
    }
    let mut full = as_read(&text[..start], hide)?;
    let result = as_read(&text[start..end], hide)?;
    full.push_str(&result);
    full.push_str(&as_read(&text[end..], hide)?);
    if full != as_read(&text, hide)? {
        return Err("ambiguous redaction boundary");
    }
    Ok(result)
}
#[test]
fn unicode_cut() {
    let hide = |s: &str| Ok(s.replace("abcdef", "***"));
    assert_eq!(hidden_head("品 abcdef end", 5, &hide).unwrap(), "品 ");
    assert_eq!(hidden_tail("品 abcdef end", 7, &hide).unwrap(), " end");
}

pub const ORDERED_PRIVATE_KEY_CUES: &[&str] = &["PRIVATE KEY", "Private-Lines:"];

pub const NEAR_CHARS: usize = 1_024;
pub const MARGIN_CHARS: usize = 32;
pub const MAX_STEPS: usize = 24;
