//! Versioned, profile-root-scoped gateway metadata. No credential file access.
use super::{
    gateway_connections_normalize as norm,
    machine_notes::{self, Lease},
};
use crate::utils::files::{atomic_json_write_with, WriteOptions};
use serde_json::{json, Value};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub const STORE_NAME: &str = "gateway-connections.json";

pub fn store_path(root: &Path) -> PathBuf {
    root.join(STORE_NAME)
}

fn raw(root: &Path) -> io::Result<Value> {
    let path = store_path(root);
    if path.is_symlink() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    match fs::read_to_string(path) {
        Ok(data) => {
            let doc: Value = serde_json::from_str(data.trim_start_matches('\u{feff}'))?;
            if !doc.is_object() {
                return Err(io::ErrorKind::InvalidData.into());
            }
            Ok(doc)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Value::Null),
        Err(e) => Err(e),
    }
}

fn view(root: &Path, doc: &Value) -> Value {
    let mut out = norm::normalize_registry(doc);
    out["revision"] = json!(doc["revision"].as_u64().unwrap_or_default());
    if let Some(rows) = out["connections"].as_array() {
        let noted = machine_notes::with_notes(rows, root);
        out["connections"] = Value::Array(noted);
    }
    out
}

pub fn read_registry(root: &Path) -> io::Result<Value> {
    Ok(view(root, &raw(root)?))
}

pub fn find_connection<'a>(registry: &'a Value, id: &str) -> Option<&'a Value> {
    registry["connections"]
        .as_array()?
        .iter()
        .find(|r| !id.is_empty() && r["id"] == id)
}

pub enum Change<'a> {
    Save(&'a Value),
    Remove(&'a str),
    Primary(&'a str),
    LastUsed(&'a str),
    LaunchMode(&'a str),
}

fn apply(reg: &mut Value, change: Change<'_>) -> norm::Checked<()> {
    match change {
        Change::Save(data) => {
            if ["headers", "ownerTokens", "token"]
                .iter()
                .any(|k| data.get(*k).is_some())
            {
                return Err("credentials require a separate host store");
            }
            let id = data["id"].as_str().unwrap_or_default();
            let merged = norm::merge_connection_input(
                data,
                find_connection(reg, id).unwrap_or(&Value::Null),
            );
            let rows = reg["connections"]
                .as_array_mut()
                .ok_or("invalid registry")?;
            let entry = norm::normalize_connection_input(&merged, rows)?;
            if let Some(row) = rows.iter_mut().find(|r| r["id"] == entry["id"]) {
                *row = entry;
            } else {
                rows.push(entry);
            }
        }
        Change::Remove("local") => return Err("cannot remove local connection"),
        Change::Remove(id) => {
            reg["connections"]
                .as_array_mut()
                .ok_or("invalid registry")?
                .retain(|r| r["id"] != id);
            if reg["primary"] == id {
                reg["primary"] = json!("local");
            }
            if reg["lastUsed"] == id {
                reg["lastUsed"] = reg["primary"].clone();
            }
        }
        Change::Primary(id) | Change::LastUsed(id) => {
            find_connection(reg, id).ok_or("unknown connection")?;
            let key = if matches!(change, Change::Primary(_)) {
                "primary"
            } else {
                "lastUsed"
            };
            reg[key] = json!(id);
        }
        Change::LaunchMode(mode @ ("primary" | "last-used")) => reg["launchMode"] = json!(mode),
        Change::LaunchMode(_) => return Err("invalid launch mode"),
    }
    Ok(())
}

/// Acquire the approved store lease, check the caller's revision, and prevent
/// metadata-only edits from erasing unsupported or credential-bearing rows.
pub fn mutate_registry<G: Lease>(
    root: &Path,
    revision: u64,
    change: Change<'_>,
    acquire: impl FnOnce(&Path) -> io::Result<G>,
) -> io::Result<Value> {
    let path = store_path(root);
    let guard = acquire(&path)?;
    let doc = raw(root)?;
    let current = norm::normalize_registry(&doc);
    let mut canonical = current.clone();
    canonical["revision"] = json!(revision);
    if doc.is_null() && revision != 0
        || !doc.is_null() && canonical != doc
        || current.get("quarantined").is_some()
    {
        return Err(io::Error::other("stale or unsupported gateway registry"));
    }
    let mut next = current.clone();
    apply(&mut next, change).map_err(io::Error::other)?;
    next = norm::normalize_registry(&next);
    if current == next && !doc.is_null() {
        return Ok(view(root, &doc));
    }
    if next.get("quarantined").is_some() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    next["revision"] = json!(revision.checked_add(1).ok_or(io::ErrorKind::InvalidData)?);
    let check = || {
        if guard.still_ours() && !path.is_symlink() && raw(root)? == doc {
            Ok(())
        } else {
            Err(io::Error::other("lost connection registry lease"))
        }
    };
    check()?;
    atomic_json_write_with(
        &path,
        &next,
        &WriteOptions {
            create_mode: Some(0o600),
            mode: Some(0o600),
            before_replace: Some(&check),
            ..Default::default()
        },
        false,
        true,
    )?;
    Ok(view(root, &next))
}

pub fn local_machine_display_name(root: &Path) -> Option<String> {
    let reg = read_registry(root).ok()?;
    let label = find_connection(&reg, "local")?["label"].as_str()?.trim();
    if matches!(
        label.to_lowercase().as_str(),
        "" | "this device"
            | "this computer"
            | "amateras host"
            | "amateras machine"
            | "local"
            | "localhost"
    ) || label.contains(['@', ':', '[', ']'])
        || (label.contains('.') && !label.contains(' '))
    {
        return None;
    }
    Some(label.to_owned())
}

pub const ORDERED_SERVER_FIELDS: &[&str] = &[
    "cloudAccountId",
    "cloudMachineId",
    "autoDiscovered",
    "cloudSelfAccountId",
    "cloudSelfLabel",
    "portalAgentId",
];

pub const ORDERED_CARRIED_KEYS: &[&str] = &["importedFrom", "importNotices", "quarantinedOverflow"];

pub const ORDERED_REGISTRY_KEYS: &[&str] = &[
    "version",
    "primary",
    "launchMode",
    "lastUsed",
    "connections",
    "quarantined",
    "disconnectedCloudMachines",
];

crate::native::inputs::fields! {
    Payload {
        description,
        id,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Guard(bool);
    impl Lease for Guard {
        fn still_ours(&self) -> bool {
            self.0
        }
    }

    #[test]
    fn lease_and_revision_prevent_stale_writes() {
        let root =
            std::env::temp_dir().join(format!("amateras-connections-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let data = json!({"kind":"remote","label":"Desk","url":"https://example.org"});
        assert!(mutate_registry(&root, 0, Change::Save(&data), |_| Ok(Guard(false))).is_err());
        assert!(!store_path(&root).exists());
        let reg = mutate_registry(&root, 0, Change::Save(&data), |_| Ok(Guard(true))).unwrap();
        assert_eq!(reg["revision"], 1);
        assert!(mutate_registry(&root, 0, Change::Remove("desk"), |_| Ok(Guard(true))).is_err());
        assert!(find_connection(&read_registry(&root).unwrap(), "desk").is_some());
        fs::remove_dir_all(&root).unwrap();
    }
}
