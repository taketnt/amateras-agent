//! Read-only legacy chat discovery with explicit same-user native gateway adoption.
use crate::{
    gateway::session_local_migration::legacy_row,
    persistence::{
        authority::vocabulary::OwnerRule,
        conversation::lineage::LineageRepository,
        sqlite::{
            authority::_local_migration::legacy_adoption_scan,
            conversation::{_store::sessions::get_session, lineage::SQLiteLineageRepository},
        },
    },
    session_rules::legacy_local::{self, validate_legacy_row},
};
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashSet},
    path::Path,
    time::Duration,
};

pub const MAX_FRAME_BYTES: usize = 384 * 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub struct Chat {
    pub session_id: String,
    pub source: String,
}

pub fn adoptable_sessions(
    path: &Path,
    profile: &str,
    owner: &OwnerRule,
) -> Result<Vec<Chat>, String> {
    if owner.host_subject.trim().is_empty() || profile.trim().is_empty() {
        return Err("missing local owner or profile".into());
    }
    let error = |e: rusqlite::Error| {
        let why = e.to_string();
        if why.contains("locked") || why.contains("busy") {
            "Session store is locked. Close the other writer and retry.".to_owned()
        } else if why.contains("no such") {
            "Session store needs an upgrade. Run amateras sessions repair.".to_owned()
        } else {
            "Cannot read session store. Run amateras sessions repair.".to_owned()
        }
    };
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    let db = Connection::open_with_flags(path, flags).map_err(error)?;
    db.busy_timeout(Duration::ZERO).map_err(error)?;
    let tx = db.unchecked_transaction().map_err(error)?;
    let scan = legacy_adoption_scan(&tx, owner)
        .map_err(|_| "Cannot scan local history. Check the store with amateras sessions repair.")?;
    let rule = legacy_local::OwnerRule {
        host_subject: owner.host_subject.clone(),
        login_providers: owner.login_providers.clone(),
        messaging_labels: owner.messaging_labels.clone(),
    };
    let lineage = SQLiteLineageRepository::new(&tx);
    let mut seen = HashSet::new();
    let mut found = Vec::new();
    for id in scan.session_ids {
        let tip = lineage.tip(id).map_err(error)?.0;
        if !seen.insert(tip.clone()) {
            continue;
        }
        let Some(row) = get_session(&tx, &tip).map_err(error)? else {
            continue;
        };
        let chat = row["chat_id"]
            .as_str()
            .filter(|v| !v.is_empty())
            .unwrap_or(&tip);
        if scan.marked.contains(chat)
            || validate_legacy_row(
                profile,
                &legacy_row(&row),
                Some(&rule.host_subject),
                Some(&rule),
            )
            .is_err()
        {
            continue;
        }
        found.push(Chat {
            session_id: tip,
            source: row["source"].as_str().unwrap_or_default().to_owned(),
        });
    }
    Ok(found)
}

pub enum ResumeError {
    Refused {
        reason: String,
        field: Option<String>,
        detail: Option<String>,
    },
    Transport,
}

/// The host verifies the profile, OS user and explicitly authorized native connection.
/// The connection must close on drop. A refusal never falls back to another identity.
pub trait NativeGateway {
    fn resume(&mut self, id: &str) -> Result<Value, ResumeError>;
    fn detach(&mut self, id: &str, subscription: &str) -> Result<(), String>;
}

fn refusal(reason: &str, field: Option<String>, detail: Option<String>) -> String {
    let why = match reason {
        "launch_credentials_unavailable" => {
            "saved model route unavailable, open once and pick a model".into()
        }
        "not_found" => "another identity or profile may own this chat".into(),
        _ => match (field, detail) {
            (Some(f), Some(d)) if !f.is_empty() && !d.is_empty() => format!("{f}: {d}"),
            _ => "refused by the gateway".into(),
        },
    };
    format!("{reason} ({why})")
}

pub fn adopt_sessions(
    rows: &[Chat],
    client: &mut impl NativeGateway,
    mut report: impl FnMut(String),
) -> Result<(usize, BTreeMap<String, usize>), String> {
    let mut adopted = 0;
    let mut skipped = BTreeMap::new();
    for (i, row) in rows.iter().enumerate() {
        let snapshot = match client.resume(&row.session_id) {
            Ok(snapshot) => snapshot,
            Err(ResumeError::Refused {
                reason,
                field,
                detail,
            }) => {
                *skipped.entry(refusal(&reason, field, detail)).or_insert(0) += 1;
                continue;
            }
            Err(ResumeError::Transport) => return Err("Gateway connection/read failed".into()),
        };
        let id = snapshot["session_id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or(&row.session_id);
        let subscription = snapshot["subscription_id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or("Missing gateway subscription")?;
        client
            .detach(id, subscription)
            .map_err(|_| "Gateway detach failed")?;
        adopted += 1;
        if (i + 1) % 25 == 0 {
            report(format!("  {}/{} …", i + 1, rows.len()));
        }
    }
    Ok((adopted, skipped))
}

pub fn cmd_adopt<G: NativeGateway>(
    home: &Path,
    profile: &str,
    owner: &OwnerRule,
    dry_run: bool,
    connect_native: impl FnOnce(&Path, &OwnerRule, usize) -> Result<G, String>,
    mut report: impl FnMut(String),
) -> Result<(), String> {
    let path = home.join("state.db");
    if !path
        .try_exists()
        .map_err(|_| "Cannot check session database")?
    {
        report(format!("No session database at {}", path.display()));
        return Ok(());
    }
    let rows = adoptable_sessions(&path, profile, owner)?;
    if rows.is_empty() {
        report("Nothing to adopt.".into());
        return Ok(());
    }
    let mut counts = BTreeMap::new();
    for row in &rows {
        *counts.entry(&row.source).or_insert(0usize) += 1;
    }
    let labels: Vec<_> = counts.iter().map(|(s, n)| format!("{n} {s}")).collect();
    report(format!(
        "{} pre-gateway chats to adopt ({})",
        rows.len(),
        labels.join(", ")
    ));
    if dry_run {
        report("Dry run. Nothing was adopted.".into());
        return Ok(());
    }
    let mut client = connect_native(home, owner, MAX_FRAME_BYTES)?;
    let (count, skipped) = adopt_sessions(&rows, &mut client, &mut report)?;
    report(format!("Adopted {count} chats."));
    for (reason, n) in skipped {
        report(format!("Skipped {n} ({reason})"));
    }
    Ok(())
}

pub fn lookup_skip_hints(key: &str) -> Option<&'static str> {
    match key {
        "launch_credentials_unavailable" => {
            Some("its saved model route is gone; open it once and pick a model")
        }
        "not_found" => Some("not adoptable here (another identity or profile owns it)"),
        _ => None,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Snapshot {
        session_id,
    }
}

crate::native::inputs::required! {
    Snapshot {
        subscription_id,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[derive(Default)]
    struct Client(usize);
    impl NativeGateway for Client {
        fn resume(&mut self, id: &str) -> Result<Value, ResumeError> {
            self.0 += 1;
            if id == "other" {
                return Err(ResumeError::Refused {
                    reason: "not_found".into(),
                    field: None,
                    detail: None,
                });
            }
            Ok(json!({"session_id":"tip","subscription_id":"sub"}))
        }

        fn detach(&mut self, id: &str, subscription: &str) -> Result<(), String> {
            assert_eq!((id, subscription), ("tip", "sub"));
            Ok(())
        }
    }

    #[test]
    fn refusals_are_counted_without_retry() {
        let rows = ["old", "other"].map(|id| Chat {
            session_id: id.into(),
            source: "cli".into(),
        });
        let mut client = Client::default();
        let (n, skipped) = adopt_sessions(&rows, &mut client, |_| {}).unwrap();
        assert_eq!((n, client.0), (1, 2));
        assert_eq!(skipped.values().copied().sum::<usize>(), 1);
    }
}
