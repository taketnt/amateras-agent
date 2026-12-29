//! Session ID recognition for recovery. A match says nothing about ownership.
pub const DEFAULT_HEX_LEN: usize = 6;
fn digits(s: &str, n: usize) -> bool {
    s.len() == n && s.bytes().all(|b| b.is_ascii_digit())
}
fn hex(s: &str, n: usize) -> bool {
    s.len() == n
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn stamp(s: &str) -> bool {
    s.split_once('_')
        .is_some_and(|(a, b)| digits(a, 8) && digits(b, 6))
}

pub fn is_known_session_id(value: &str) -> bool {
    if value.as_bytes().get(15) == Some(&b'_') && value.get(..15).is_some_and(stamp) {
        return true;
    }
    let value = value.strip_suffix('\n').unwrap_or(value);
    if let Some(rest) = value.strip_prefix("cron_") {
        return rest.len() > 16
            && rest.as_bytes()[rest.len() - 16] == b'_'
            && rest.get(rest.len() - 15..).is_some_and(stamp)
            && rest.as_bytes()[0].is_ascii_alphanumeric()
            && rest
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
    }
    if let Some(rest) = value.strip_prefix("bg_") {
        return hex(rest, 6)
            || rest
                .split_once('_')
                .is_some_and(|(t, id)| digits(t, 6) && hex(id, 6));
    }
    if let Some(rest) = value
        .strip_prefix("room_")
        .or_else(|| value.strip_prefix("run_"))
    {
        return hex(rest, 32);
    }
    if let Some(rest) = value.strip_prefix("api-") {
        return hex(rest, 16);
    }
    if let Some(rest) = value.strip_prefix("api_") {
        return rest.split_once('_').is_some_and(|(t, id)| {
            t.len() >= 9 && t.bytes().all(|b| b.is_ascii_digit()) && hex(id, 8)
        });
    }
    if value.len() != 36 {
        return false;
    }
    let mut parts = value.split('-');
    [8, 4, 4, 4, 12]
        .into_iter()
        .all(|n| parts.next().is_some_and(|s| hex(s, n)))
        && value.as_bytes()[14] == b'4'
        && b"89ab".contains(&value.as_bytes()[19])
}

/// Stamp is an optional pre-captured local YYYYMMDD_HHMMSS. SQLite provides
/// the process-local clock and random bytes without touching any state file.
pub fn new_session_id(timestamp: Option<&str>, hex_len: usize) -> rusqlite::Result<String> {
    if timestamp.is_some_and(|v| !stamp(v)) {
        return Err(rusqlite::Error::InvalidQuery);
    }
    let db = rusqlite::Connection::open_in_memory()?;
    let (prefix, mut id): (String, Vec<u8>) = db.query_row(
        "SELECT coalesce(?1,strftime('%Y%m%d_%H%M%S','now','localtime')),randomblob(16)",
        [timestamp],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    id[6] = (id[6] & 0x0f) | 0x40;
    id[8] = (id[8] & 0x3f) | 0x80;
    let suffix = id.iter().fold(String::with_capacity(32), |mut s, b| {
        use std::fmt::Write;
        write!(s, "{b:02x}").unwrap();
        s
    });
    Ok(format!("{prefix}_{}", &suffix[..hex_len.min(32)]))
}
