//! Journal transitions for an explicitly confirmed, host-controlled migration.
use super::gateway_migrate_backends_plan::{build_plan, exit_code, APPLY_STEPS, EXIT_OK};
use crate::utils::files::{atomic_json_write_with, WriteOptions};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{fs, io, path::Path};

pub const MANIFEST_NAME: &str = "backend_migration.json";

pub fn read_manifest(home: &Path) -> io::Result<Option<Value>> {
    let path = home.join(MANIFEST_NAME);
    match fs::symlink_metadata(&path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
        Ok(m) if !m.is_file() => return Err(io::Error::other("invalid migration path")),
        _ => {}
    }
    let raw = fs::read_to_string(path)?;
    let data: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}'))?;
    if !matches!(
        data["state"].as_str(),
        Some("running" | "failed" | "done" | "restored" | "rolled_back")
    ) || !data["steps"].is_array()
        || ["old_backend", "gateway", "backups", "dial"]
            .iter()
            .any(|&k| !data[k].is_object())
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid migration record",
        ));
    }
    Ok(Some(data))
}

fn write_manifest(home: &Path, data: &Value) -> io::Result<()> {
    let path = home.join(MANIFEST_NAME);
    if path.is_symlink() {
        return Err(io::Error::other("refusing linked manifest"));
    }
    atomic_json_write_with(
        &path,
        data,
        &WriteOptions {
            mode: Some(0o600),
            fsync_dir: true,
            ..Default::default()
        },
        false,
        true,
    )
}

// Match the upstream sorted field order, separators and ASCII escaping.
fn literal(value: &Value) -> Option<String> {
    if value.is_object() || value.is_array() {
        return None;
    }
    let mut out = String::new();
    for c in value.to_string().encode_utf16() {
        if c < 127 {
            out.push(c as u8 as char);
        } else {
            out.push_str(&format!("\\u{c:04x}"));
        }
    }
    Some(out)
}

pub fn plan_token(plan: &Value) -> Option<String> {
    let rec = &plan["old_backend"];
    let kind = rec["supervisor"].as_str()?;
    let managed = kind != "manual" && rec["unit"].as_str().is_some_and(|s| !s.is_empty());
    let identity = [
        ("new", json!(plan["new_address"].as_str()?)),
        ("old", json!(plan["old_address"].as_str()?)),
        (
            "pid",
            if managed {
                Value::Null
            } else {
                rec["pid"].clone()
            },
        ),
        (
            "scope",
            if managed {
                rec["scope"].clone()
            } else {
                Value::Null
            },
        ),
        (
            "start_time",
            if managed {
                Value::Null
            } else {
                rec["start_time"].clone()
            },
        ),
        ("supervisor", json!(kind)),
        (
            "unit",
            if managed {
                rec["unit"].clone()
            } else {
                Value::Null
            },
        ),
    ];
    let mut parts = Vec::new();
    for (key, value) in identity {
        parts.push(format!("\"{key}\": {}", literal(&value)?));
    }
    let bytes = format!("{{{}}}", parts.join(", "));
    Some(format!("{:x}", Sha256::digest(bytes.as_bytes()))[..32].to_owned())
}

pub fn status_payload_from(data: &Value, same_process: Option<bool>) -> Value {
    let mut message = data["message"].as_str().unwrap_or("").to_owned();
    if data["state"] == "running" && same_process == Some(false) {
        if !message.is_empty() {
            message.push_str("; ");
        }
        message.push_str("interrupted: recovery required");
    }
    let steps: Vec<_> = data["steps"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|s| json!({"name":s["name"],"state":s["state"]}))
        .collect();
    json!({"state":data["state"].as_str().unwrap_or("none"),"step":data["step"].as_str().unwrap_or(""),
        "steps":steps,"message":message,"old_address":data["old_address"].as_str().unwrap_or(""),
        "new_address":data["new_address"].as_str().unwrap_or(""),
        "started_at":data["started_at"].as_f64().unwrap_or_default(),"finished_at":data["finished_at"],
        "manual_steps":if data["state"] == "failed" && data["manual_steps"].is_array() { data["manual_steps"].clone() } else { json!([]) }})
}

/// Implementors must hold the migration lock throughout, validate snapshots and
/// recheck ownership and active turns immediately before disruptive operations.
pub trait MigrationHost {
    fn locked_inventory(&mut self) -> Result<Value, String>;
    fn verified_backups(&mut self, plan: &Value) -> Result<Value, String>;
    fn perform(&mut self, step: &str, plan: &Value) -> Result<(), String>;
    fn undo(&mut self, step: &str, record: &Value) -> Result<(), String>;
    fn now(&self) -> f64;
    fn process_start(&self) -> f64;
}

pub fn apply(host: &mut impl MigrationHost, home: &Path, expected: &str) -> Result<Value, String> {
    let inventory = host.locked_inventory()?;
    let plan = build_plan(&inventory, false);
    if plan["home"].as_str().map(Path::new) != Some(home)
        || exit_code(&plan) != EXIT_OK
        || plan_token(&plan).as_deref() != Some(expected)
    {
        return Err("blocked or changed migration plan".into());
    }
    if read_manifest(home)
        .map_err(|e| e.to_string())?
        .is_some_and(|m| !matches!(m["state"].as_str(), Some("restored" | "rolled_back")))
    {
        return Err("existing migration requires review".into());
    }
    let backups = host.verified_backups(&plan)?;
    if !backups.is_object() || backups.get("config").is_none() || backups.get("env").is_none() {
        return Err("incomplete recovery snapshot".into());
    }
    let steps: Vec<_> = APPLY_STEPS.iter().map(|&name|
        json!({"name":name,"state":if name == "preflight" { "done" } else { "pending" }})).collect();
    let mut record = json!({"version":1,"kind":"apply","state":"running","step":"manifest",
        "message":"","steps":steps,"entered":[],"old_address":plan["old_address"],
        "new_address":plan["new_address"],"old_backend":plan["old_backend"],
        "gateway":plan["gateway"],"dial":plan["dial"],"backups":backups,
        "started_at":host.now(),"finished_at":null,"pid":std::process::id(),
        "pid_start_time":host.process_start()});
    let save = |m: &Value| write_manifest(home, m).map_err(|e| e.to_string());
    save(&record)?;
    for (index, &step) in APPLY_STEPS.iter().enumerate().skip(1) {
        record["step"] = json!(step);
        let action = !matches!(step, "manifest" | "webapp_bundle");
        if action {
            record["entered"].as_array_mut().unwrap().push(json!(step));
        }
        record["steps"][index]["state"] = json!("running");
        save(&record)?;
        if action {
            if let Err(reason) = host.perform(step, &plan) {
                record["steps"][index]["state"] = json!("failed");
                record["message"] = json!("migration interrupted during apply");
                save(&record)?;
                let mut restored = true;
                for name in record["entered"].as_array().unwrap().iter().rev() {
                    if host.undo(name.as_str().unwrap(), &record).is_err() {
                        restored = false;
                        break;
                    }
                }
                record["state"] = json!(if restored { "rolled_back" } else { "failed" });
                record["finished_at"] = json!(host.now());
                save(&record)?;
                return Err(reason);
            }
        }
        record["steps"][index]["state"] = json!("done");
        save(&record)?;
    }
    record["state"] = json!("done");
    record["finished_at"] = json!(host.now());
    save(&record)?;
    Ok(status_payload_from(&record, None))
}

crate::native::failure::named! {
    StepFailed: ["RuntimeError", "Exception"],
}

pub fn matches_enabled(value: &str) -> bool {
    matches!(
        value,
        "enabled" | "enabled-runtime" | "linked" | "linked-runtime" | "alias" | "indirect"
    )
}

pub const ORDERED_RESTORE_STEPS: &[&str] = &[
    "stop_gateway",
    "restore_files",
    "restore_gateway_service",
    "start_old_backend",
    "verify_old_backend",
];

pub fn matches_respawned(value: &str) -> bool {
    matches!(value, "manual" | "startup-folder")
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        kind,
        registration_retry,
        state,
    }
    Result {
        callback,
        client_id,
    }
    Status {
        gateway_state,
        health,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Manifest {
        old_backend || {},
    }
    Rec {
        pid,
        scope,
        start_time,
        supervisor,
        unit,
        was_loaded,
    }
    Unit {
        active,
        enabled,
    }
}

crate::native::inputs::required! {
    Before {
        providers,
    }
    Data {
        entered,
        steps,
    }
    Dial {
        host,
    }
    Gs {
        active,
        running_pid,
    }
    GwBefore {
        active,
        enabled,
        installed,
    }
    Legacy {
        unit,
    }
    Manifest {
        dial,
    }
    Payload {
        manual_steps,
        state,
        step,
        steps,
    }
    Rec {
        pid,
        scope,
        supervisor,
        unit,
        unit_path,
    }
    Seen {
        pid,
    }
    Stray {
        chats,
        idle_exit,
        pid,
    }
    Unit {
        backup,
        path,
        unit,
    }
    View {
        steps,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Old {
        mode ["mode"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Rec {
        was_active_or_was_loaded ["was_active", "was_loaded"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Again {
        pid,
        start_time,
    }
    Dial {
        old_host,
        verify_hosts,
    }
    Old {
        argv || [],
        mode,
    }
    Prior {
        callback,
    }
    Stray {
        system_unit,
    }
}

crate::native::inputs::edits! {
    Data {
        setdefault_entered insert ["entered"] => [],
    }
    Prior {
        pop_callback remove ["callback"],
    }
}

crate::native::inputs::assign! {
    Backups {
        set_launcher_argv ["launcher_argv"],
        set_launcher_env ["launcher_env"],
        set_registration ["registration"],
        set_registration_mode ["registration_mode"],
    }
    Data {
        set_message ["message"],
        set_step ["step"],
    }
}

crate::native::inputs::checks! {
    Data {
        has_registration_retry ["registration_retry"] truthy,
        kind_is_apply ["kind"] eq => "apply",
    }
    Rec {
        has_pid ["pid"] truthy,
        has_was_active ["was_active"] truthy,
        has_was_loaded ["was_loaded"] truthy,
        scope_is_not_user ["scope"] ne => "user",
        start_time_is_null ["start_time"] eq => null,
        supervisor_is_manual ["supervisor"] eq => "manual",
        supervisor_is_not_manual ["supervisor"] ne => "manual",
        supervisor_is_not_systemd ["supervisor"] ne => "systemd",
        supervisor_is_scheduled_task ["supervisor"] eq => "scheduled-task",
        unit_file_state_is_not_disabled ["unit_file_state"] ne => "disabled",
    }
    Status {
        health_is_missing ["health"] eq => "missing",
    }
}

crate::native::inputs::normalized! {
    Rec {
        unit_path_strip ["unit_path"] trim false true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn managed_identity_tracks_scope_and_manual_identity_tracks_process() {
        let mut plan = json!({"old_address":"a:1","new_address":"b:1",
            "old_backend":{"supervisor":"systemd","unit":"a","scope":"user","pid":1}});
        let first = plan_token(&plan).unwrap();
        plan["old_backend"]["pid"] = json!(2);
        assert_eq!(plan_token(&plan).unwrap(), first);
        plan["old_backend"]["scope"] = json!("system");
        assert_ne!(plan_token(&plan).unwrap(), first);
        plan["old_backend"]["supervisor"] = json!("manual");
        let token = plan_token(&plan).unwrap();
        plan["old_backend"]["pid"] = json!(3);
        assert_ne!(plan_token(&plan).unwrap(), token);
    }

    #[test]
    fn status_never_returns_backup_details() {
        let m = json!({"state":"running","backups":{"config":"hidden"}});
        let view = status_payload_from(&m, Some(false));
        assert!(view["message"].as_str().unwrap().contains("interrupted"));
        assert!(view.get("backups").is_none());
    }
}
