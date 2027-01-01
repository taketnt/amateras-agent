//! Local operator commands for profile-scoped direct-message pairing.
use super::subcommands::{_shared::Parsed, pairing as arguments};
use crate::amateras_constants::get_amateras_home;
use crate::gateway::{
    pairing::{looks_like_request_id, PairingStore},
    platform_registry::SUPPORTED,
    session_authorities::served_profile_name,
};
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde_json::Value;
use std::{
    fmt::Write,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

type Output = Result<String, (i32, String)>;
const USAGE: &str = "Usage: amateras pairing {list|approve|revoke|clear-pending}\nRun 'amateras pairing --help' for details.";
const EMPTY: &str = "No pairing data found. No one has tried to pair yet.";
const CLEARED: &str = "No pending requests to clear.";

fn available(platform: &str) -> bool {
    platform != "api_server" && SUPPORTED.contains(&platform)
}

fn printable(value: &str) -> String {
    value
        .chars()
        .filter(|c| {
            !c.is_control() && !matches!(*c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .collect()
}

fn field(row: &Value, name: &str) -> String {
    printable(row[name].as_str().unwrap_or_default())
}

fn store_error(_: rusqlite::Error) -> (i32, String) {
    (1, "Could not access the local pairing store.".into())
}

fn cmd_list(store: &PairingStore, now: i64) -> Output {
    let mut pending = store.list_pending(None, now).map_err(store_error)?;
    let mut approved = store.list_approved(None).map_err(store_error)?;
    let supported = |row: &Value| row["platform"].as_str().is_some_and(available);
    pending.retain(supported);
    approved.retain(supported);
    if pending.is_empty() && approved.is_empty() {
        return Ok(EMPTY.into());
    }
    let mut out = String::new();
    if pending.is_empty() {
        out.push_str("  No pending pairing requests.\n");
    } else {
        let _ = writeln!(out, "  Pending Pairing Requests ({})", pending.len());
        let _ = writeln!(
            out,
            "  {:<12} {:<18} {:<20} {:<20} Age",
            "Platform", "Request ID", "User ID", "Name"
        );
        let _ = writeln!(
            out,
            "  {:<12} {:<18} {:<20} {:<20} ---",
            "--------", "----------", "-------", "----"
        );
        for p in pending {
            let id = field(&p, "request_id");
            let _ = writeln!(
                out,
                "  {:<12} {:<18} {:<20} {:<20} {}m ago",
                field(&p, "platform"),
                if id.is_empty() { "-" } else { &id },
                field(&p, "user_id"),
                field(&p, "user_name"),
                p["age_minutes"].as_i64().unwrap_or_default()
            );
        }
        out.push_str("\n  Approve with: amateras pairing approve <platform> <request-id>\n");
        out.push_str("  The code the bot sent the user by DM also works.\n");
    }
    if approved.is_empty() {
        out.push_str("\n  No approved users.\n");
    } else {
        let _ = writeln!(out, "\n  Approved Users ({})", approved.len());
        let _ = writeln!(out, "  {:<12} {:<20} Name", "Platform", "User ID");
        let _ = writeln!(out, "  {:<12} {:<20} ----", "--------", "-------");
        for a in approved {
            let _ = writeln!(
                out,
                "  {:<12} {:<20} {}",
                field(&a, "platform"),
                field(&a, "user_id"),
                field(&a, "user_name")
            );
        }
    }
    Ok(out)
}

// PairingStore deliberately returns None for both a lockout and a missing code.
// Only the operator sees the lockout time. No code or digest is included in diagnostics.
fn lockout_until(path: &Path, profile: &str, platform: &str) -> rusqlite::Result<Option<i64>> {
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.query_row(
        "SELECT until_ts FROM pairing_limits WHERE profile=?1 AND platform=?2",
        [profile, platform],
        |row| row.get(0),
    )
    .optional()
}

fn approve_failed(platform: &str, now: i64, until: Option<i64>) -> (i32, String) {
    if let Some(end) = until.filter(|end| *end > now) {
        let mins = end.saturating_sub(now) / 60;
        return (1, format!("Platform '{platform}' is locked out after too many failed approval attempts.\nLockout clears in ~{mins} minute(s)."));
    }
    (1, format!("Pairing request or code not found or expired for platform '{platform}'.\nRun 'amateras pairing list' to see pending requests."))
}

fn dispatch(store: &mut PairingStore, args: &Value, now: i64, path: Option<&Path>) -> Output {
    let platform = args["platform"]
        .as_str()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let p = platform.as_str();
    match args["pairing_action"].as_str() {
        Some("list") => cmd_list(store, now),
        Some("clear-pending") => {
            let mut count = 0;
            for platform in SUPPORTED.into_iter().filter(|s| available(s)) {
                count += store.clear_pending(Some(platform)).map_err(store_error)?;
            }
            if count == 0 {
                Ok(CLEARED.into())
            } else {
                Ok(format!("Cleared {count} pending pairing request(s)."))
            }
        }
        Some("approve" | "revoke") if !available(p) => {
            Err((2, "Unsupported pairing platform.".into()))
        }
        Some("approve") => {
            let code = args["code"].as_str().unwrap_or_default().trim();
            if code.is_empty() {
                return Err((2, "A pairing request ID or code is required.".into()));
            }
            let result = if looks_like_request_id(code) {
                store.approve_request(p, code, now)
            } else {
                store.approve_code(p, code, now)
            }
            .map_err(store_error)?;
            let Some(row) = result else {
                let until = match path {
                    Some(file) => lockout_until(file, store.profile(), p).map_err(store_error)?,
                    None => None,
                };
                return Err(approve_failed(p, now, until));
            };
            let uid = field(&row, "user_id");
            let name = field(&row, "user_name");
            let display = if name.is_empty() {
                uid
            } else {
                format!("{name} ({uid})")
            };
            Ok(format!("Approved! User {display} on {p} can now use the bot.\nThey'll be recognized automatically on their next message."))
        }
        Some("revoke") => {
            let id = args["user_id"].as_str().unwrap_or_default();
            if id.trim().is_empty()
                || id.trim() != id
                || id == "*"
                || id.chars().any(char::is_control)
            {
                return Err((2, "Invalid user ID.".into()));
            }
            if store.revoke(p, id).map_err(store_error)? {
                Ok(format!("Revoked access for user {} on {p}.", printable(id)))
            } else {
                Err((
                    1,
                    format!("User {} not found in approved list for {p}.", printable(id)),
                ))
            }
        }
        _ => Ok(USAGE.into()),
    }
}

fn parse(words: &[&str]) -> Result<Parsed, (i32, String)> {
    let mut command = vec!["pairing"];
    command.extend_from_slice(words);
    arguments::parse(&command).map_err(|_| (2, USAGE.into()))
}

pub fn run(words: &[&str]) -> Output {
    let args = match parse(words)? {
        Parsed::Help(text) => return Ok(text),
        Parsed::Args(args) => args,
    };
    if args["pairing_action"].is_null() {
        return Ok(USAGE.into());
    }
    let home = get_amateras_home().map_err(|e| (1, e))?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| (1, "Invalid system clock.".into()))?
        .as_secs() as i64;
    run_at(&args, &home, now)
}

fn run_at(args: &Value, home: &Path, now: i64) -> Output {
    let invalid = || (1, "Invalid local pairing database path.".into());
    if !home.is_absolute() {
        return Err(invalid());
    }
    let path = home.join("platforms/pairing/pairing.sqlite3");
    if !path.try_exists().map_err(|_| invalid())? {
        // No persistent request can exist. Do not create a profile on an empty lookup.
        let mut empty = PairingStore::new(
            Connection::open_in_memory().map_err(store_error)?,
            "default",
        )
        .map_err(store_error)?;
        return dispatch(&mut empty, args, now, None);
    }
    let root = home.canonicalize().map_err(|_| invalid())?;
    let path = root.join("platforms/pairing/pairing.sqlite3");
    if !path.is_file() || path.canonicalize().map_err(|_| invalid())? != path {
        return Err(invalid());
    }
    let profile = served_profile_name(&root);
    let db = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_WRITE)
        .map_err(store_error)?;
    let mut store = PairingStore::new(db, profile).map_err(store_error)?;
    dispatch(&mut store, args, now, Some(&path))
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        user_name || "",
    }
}

crate::native::inputs::required! {
    Result {
        user_id,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn invoke(store: &mut PairingStore, words: &[&str], now: i64) -> Output {
        let Parsed::Args(args) = parse(words)? else {
            panic!()
        };
        dispatch(store, &args, now, None)
    }

    #[test]
    fn lifecycle_by_request_id_and_code() {
        let mut store = PairingStore::new(Connection::open_in_memory().unwrap(), "demo").unwrap();
        let code = store
            .generate_code_with("slack", "U1", "A\nB", 10, |b| {
                b.fill(2);
                Ok(())
            })
            .unwrap()
            .unwrap();
        let list = invoke(&mut store, &["list"], 70).unwrap();
        assert!(list.contains("0202020202020202") && list.contains("1m ago"));
        assert!(!list.contains(&code) && !list.contains("A\nB"));
        invoke(&mut store, &["approve", " SLACK ", "0202020202020202"], 71).unwrap();
        assert!(store.is_approved("slack", "U1").unwrap());
        invoke(&mut store, &["revoke", "slack", "U1"], 72).unwrap();
        assert!(!store.is_approved("slack", "U1").unwrap());
        let code = store
            .generate_code_with("line", "U2", "", 73, |b| {
                b.fill(3);
                Ok(())
            })
            .unwrap()
            .unwrap();
        invoke(&mut store, &["approve", "line", &code.to_lowercase()], 74).unwrap();
        assert!(store.is_approved("line", "U2").unwrap());
    }

    #[test]
    fn wrong_platform_and_expiry_do_not_grant_access() {
        let mut store = PairingStore::new(Connection::open_in_memory().unwrap(), "p").unwrap();
        let code = store
            .generate_code_with("teams", "u", "name", 100, |b| {
                b.fill(4);
                Ok(())
            })
            .unwrap()
            .unwrap();
        let e = invoke(&mut store, &["approve", "api_server", &code], 101).unwrap_err();
        assert_eq!(e.0, 2);
        let e = invoke(&mut store, &["approve", "teams", &code], 3701).unwrap_err();
        assert!(!e.1.contains(&code));
        assert!(!store.is_approved("teams", "u").unwrap());
        assert!(approve_failed("teams", 100, Some(160))
            .1
            .contains("~1 minute"));
    }

    #[test]
    fn clear_pending_preserves_approved_users() {
        let mut store = PairingStore::new(Connection::open_in_memory().unwrap(), "p").unwrap();
        for (i, p) in ["a2a", "google_chat"].into_iter().enumerate() {
            store
                .generate_code_with(p, "u", "", 1, |b| {
                    b.fill(i as u8);
                    Ok(())
                })
                .unwrap()
                .unwrap();
        }
        invoke(&mut store, &["approve", "a2a", "0000000000000000"], 2).unwrap();
        let clear = invoke(&mut store, &["clear-pending"], 3).unwrap();
        assert!(clear.contains("Cleared 1"));
        assert!(store.list_pending(None, 4).unwrap().is_empty());
        assert!(store.is_approved("a2a", "u").unwrap());
    }
}
