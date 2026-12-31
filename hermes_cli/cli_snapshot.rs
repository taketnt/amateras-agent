//! Offline restore with an explicit local maintenance handoff.
use crate::{
    amateras_constants::get_amateras_home, persistence::sqlite::_registry::close_all_under,
};
use serde_json::Value;
use std::path::Path;
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Offline,
    RemoteChat,
    LocalChat,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ResultKind {
    Usage(Option<String>),
    InvalidNumber(usize),
    NotFound(String),
    Incomplete(String),
    Restored {
        id: String,
        restart_recommended: bool,
    },
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Owner {
    Manual,
    Satellite,
}

/// All operations are scoped to a single explicitly authorized local home.
/// No gateway key or route settings are part of the reattach contract.
pub trait SnapshotHost {
    fn list(&self, limit: usize) -> Result<Vec<String>, String>;
    fn mode(&self) -> Mode;
    fn validated_target(&self, home: &Path, id: &str) -> Result<bool, String>;
    fn authorize_restore(&self, home: &Path, id: &str) -> bool;
    fn close_session_db(&mut self) -> Result<(), String>;
    /// Verify readiness and pin the owner identity. Reject supervised relaunch.
    fn pin_owner(&mut self, home: &Path) -> Result<Owner, String>;
    fn close_reader(&mut self) -> Result<(), String>;
    fn disconnect_local(&mut self) -> Result<(), String>;
    /// Exclusive marker creation. False means a user-owned marker exists.
    fn park(&mut self) -> Result<bool, String>;
    fn remove_own_marker(&mut self) -> Result<(), String>;
    /// True only on acknowledged unserve, or pending without error.
    fn unserve(&mut self) -> Result<bool, String>;
    fn pause_confirmed(&mut self, timeout: Duration) -> Result<bool, String>;
    fn wait_unowned(&mut self) -> Result<bool, String>;
    fn restore_offline(&mut self, home: &Path, id: &str) -> Result<bool, String>;
    fn serve_confirmed(&mut self) -> Result<bool, String>;
    fn invalidate_caches(&mut self);
    /// Hand over any existing session lease. None means only a confirmed
    /// session-not-found result. Other failures must be returned as errors.
    fn attach_local(&mut self) -> Result<Option<Value>, String>;
    fn owner_create_without_route_or_cwd(&mut self) -> Result<Value, String>;
    fn bind(&mut self, id: &str, messages: Vec<Value>) -> Result<(), String>;
    fn finish_handoff(&mut self);
    fn breadcrumb(&mut self);
    fn warn(&mut self, message: &'static str);
}

fn history(snapshot: &Value) -> Vec<Value> {
    snapshot["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            if !matches!(
                row.get("archived"),
                None | Some(Value::Null) | Some(Value::Bool(false))
            ) && row["archived"].as_i64() != Some(0)
            {
                return None;
            }
            let mut message = row.as_object()?.clone();
            message.remove("row_id");
            Some(Value::Object(message))
        })
        .collect()
}

fn rejoin(host: &mut impl SnapshotHost) -> Result<(), String> {
    let snapshot = match host.attach_local()? {
        Some(snapshot) => snapshot,
        None => host.owner_create_without_route_or_cwd()?,
    };
    let id = snapshot["stored_session_id"]
        .as_str()
        .filter(|id| !id.trim().is_empty())
        .ok_or("Missing restored session ID")?;
    host.bind(id, history(&snapshot))
}

fn restore_gateway(host: &mut impl SnapshotHost, home: &Path, id: &str) -> Result<bool, String> {
    let owner = host.pin_owner(home)?;
    host.close_reader()?;
    close_all_under(home);
    host.disconnect_local()?;
    let mut marker = false;
    let mut accepted = false;
    let result = (|| {
        accepted = match owner {
            Owner::Satellite => {
                marker = host.park()?;
                host.unserve()?
            }
            Owner::Manual => host.pause_confirmed(Duration::from_secs(8))?,
        };
        if !accepted {
            return Err("Local gateway refused maintenance handoff".into());
        }
        if !host.wait_unowned()? {
            return Err("Gateway still owns this profile".into());
        }
        host.restore_offline(home, id)
    })();
    if marker {
        if host.remove_own_marker().is_err() {
            host.warn("Unable to remove the maintenance marker");
        } else if accepted && !matches!(host.serve_confirmed(), Ok(true)) {
            host.warn("Profile service has not resumed yet");
        }
    }
    host.invalidate_caches();
    let joined = rejoin(host);
    host.finish_handoff();
    if joined.is_ok() {
        host.breadcrumb();
    } else {
        host.warn("Could not rejoin the local session. Run /new or restart the CLI.");
    }
    result
}

fn select(raw: &str, ids: &[String]) -> Option<String> {
    let index = raw.trim().parse::<i128>().ok()?;
    let offset = usize::try_from(index).ok()?.checked_sub(1)?;
    ids.get(offset).cloned()
}

pub fn restore_snapshot_command(
    host: &mut impl SnapshotHost,
    parts: &[&str],
) -> Result<ResultKind, String> {
    let Some(&raw) = parts.get(2) else {
        return Ok(ResultKind::Usage(host.list(1)?.into_iter().next()));
    };
    let digits = raw.trim().strip_prefix(['+', '-']).unwrap_or(raw.trim());
    let id = if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
        let ids = host.list(usize::MAX)?;
        let Some(id) = select(raw, &ids) else {
            return Ok(ResultKind::InvalidNumber(ids.len()));
        };
        id
    } else {
        raw.to_owned()
    };
    if matches!(id.as_str(), "" | "." | "..")
        || id.contains(['/', '\\', ':'])
        || id.chars().any(char::is_control)
    {
        return Err("Invalid snapshot identifier".into());
    }
    let home = get_amateras_home()?
        .canonicalize()
        .map_err(|_| "Profile home unavailable")?;
    if !host.validated_target(&home, &id)? {
        return Ok(if host.list(1_000_000)?.contains(&id) {
            ResultKind::Incomplete(id)
        } else {
            ResultKind::NotFound(id)
        });
    }
    if !host.authorize_restore(&home, &id) {
        return Err("Snapshot restore not authorized".into());
    }
    let mode = host.mode();
    let restored = if mode == Mode::LocalChat {
        restore_gateway(host, &home, &id)?
    } else {
        if mode == Mode::Offline {
            host.close_session_db()?;
        }
        host.restore_offline(&home, &id)?
    };
    Ok(if restored {
        ResultKind::Restored {
            id,
            restart_recommended: mode != Mode::LocalChat,
        }
    } else if host.list(1_000_000)?.contains(&id) {
        ResultKind::Incomplete(id)
    } else {
        ResultKind::NotFound(id)
    })
}

crate::native::inputs::fields! {
    Message {
        archived,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn selector_is_one_based() {
        let ids = vec!["latest".to_owned()];
        assert_eq!(select("1", &ids).as_deref(), Some("latest"));
        for raw in ["0", "-1", "2", "999999999999999999999999999999999999999999"] {
            assert_eq!(select(raw, &ids), None);
        }
    }

    #[test]
    fn reattach_discards_archive_and_row_ids() {
        let snapshot = json!({"messages":[{"archived":true},{"row_id":3,"content":"ok"}]});
        assert_eq!(history(&snapshot), vec![json!({"content":"ok"})]);
        assert_eq!(snapshot["messages"][1]["row_id"], 3);
    }
}
