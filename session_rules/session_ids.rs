//! Session ID recognition for recovery. A match says nothing about ownership.
use crate::utils::text::decimal;
pub const DEFAULT_HEX_LEN: usize = 6;
fn digits(s: &str, n: usize) -> bool {
    s.chars().count() == n && s.chars().all(|c| decimal(c).is_some())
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
    let mut parts = value.splitn(3, '_');
    if let (Some(date), Some(time), Some(_)) = (parts.next(), parts.next(), parts.next()) {
        if digits(date, 8) && digits(time, 6) {
            return true;
        }
    }
    let value = value.strip_suffix('\n').unwrap_or(value);
    if let Some(rest) = value.strip_prefix("cron_") {
        let mut parts = rest.rsplitn(3, '_');
        let (Some(time), Some(date), Some(job)) = (parts.next(), parts.next(), parts.next()) else {
            return false;
        };
        return digits(time, 6)
            && digits(date, 8)
            && job
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphanumeric)
            && job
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
            t.chars().count() >= 9 && t.chars().all(|c| decimal(c).is_some()) && hex(id, 8)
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
    if timestamp.is_some_and(|v| !v.is_ascii() || !stamp(v)) {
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

#[cfg(test)]
mod compatibility_tests {
    use super::*;
    #[test]
    fn recovery_digits() {
        for id in [
            "２０２６１２３０_１２３４５６_",
            "cron_a_b_２０２６１２３０_１２３４５６",
            "bg_１２３４５６_abcdef",
            "api_１２３４５６７８９_01234abc",
        ] {
            assert!(is_known_session_id(id), "{id}");
        }
        for id in [
            "cron_あ_20261230_123456",
            "cron__20261230_123456",
            "api_１２３_01234abc",
            "bg_12345²_abcdef",
            "bg_123456_０12345",
        ] {
            assert!(!is_known_session_id(id), "{id}");
        }
    }
    #[test]
    fn issued_suffix() {
        for len in [DEFAULT_HEX_LEN, 8, 12, 32, 33] {
            let id = new_session_id(Some("20261230_123456"), len).unwrap();
            assert!(is_known_session_id(&id));
            let suffix = id.strip_prefix("20261230_123456_").unwrap();
            assert!(hex(suffix, len.min(32)));
            if len >= 32 {
                assert_eq!(suffix.as_bytes()[12], b'4');
                assert!(b"89ab".contains(&suffix.as_bytes()[16]));
            }
        }
    }
}
