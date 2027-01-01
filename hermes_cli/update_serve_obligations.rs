//! Persist outstanding restarts without issuing commands or starting a runtime.
use crate::utils::files::atomic_json_write;
use serde_json::{json, Value};
use std::path::Path;

pub trait ProcessIdentity {
    fn matches(&self, pid: u32, created: Option<f64>) -> Option<bool>;
    fn restart_commands(&self, unit: &str, scope: Option<&str>) -> Vec<String>;
}

fn serve(row: &Value) -> bool {
    matches!(row["kind"].as_str(), Some("serve" | "dashboard"))
}

pub fn is_unit_serve_row(row: &Value) -> bool {
    serve(row)
        && row["supervisor"] == "systemd"
        && row["detail"]["systemd_unit"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
}

pub fn is_reminder_row(row: &Value) -> bool {
    is_unit_serve_row(row) || (serve(row) && row["supervisor"] == "manual-serve")
}

fn pid(row: &Value) -> Option<u32> {
    u32::try_from(row["pid"].as_u64()?).ok().filter(|&n| n > 0)
}

fn timestamp_key(value: f64) -> String {
    let bits = value.to_bits();
    let fraction = bits & ((1_u64 << 52) - 1);
    let exponent = ((bits >> 52) & 2047) as i32;
    let leading = u8::from(exponent != 0);
    let power = exponent.max(1) - 1023;
    format!("0x{leading}.{fraction:013x}p{power:+}")
}

pub fn defer_serve(
    home: &Path,
    row: &Value,
    require_alive: bool,
    host: &impl ProcessIdentity,
) -> bool {
    let unit = is_unit_serve_row(row);
    if !is_reminder_row(row)
        || (!unit && row["restart_via"] != "respawn-argv")
        || !row["detail"].is_object()
    {
        return false;
    }
    let Some(pid) = pid(row) else { return false };
    let detail = &row["detail"];
    let Some(created) = detail["create_time"]
        .as_f64()
        .filter(|x| x.is_finite() && *x > 0.0)
    else {
        return !require_alive && host.matches(pid, None) == Some(false);
    };
    let alive = host.matches(pid, Some(created));
    if require_alive && alive != Some(true) {
        return false;
    }
    if alive == Some(false) {
        return true;
    }
    let mut saved = json!({
        "kind": row["kind"], "profile": row["profile"].as_str().unwrap_or("unknown"),
        "pid": pid, "create_time": created
    });
    if let Some(name) = detail["systemd_unit"].as_str().filter(|_| unit) {
        saved["restart"] = json!(host.restart_commands(name, detail["systemd_scope"].as_str()));
    }
    let dir = home.join("serve_restart_pending");
    let path = dir.join(format!("{pid}-{}.json", timestamp_key(created)));
    std::fs::create_dir_all(dir)
        .and_then(|_| atomic_json_write(&path, &saved))
        .is_ok()
}

pub fn host_owes_no_gateway_restart(
    home: &Path,
    records: impl IntoIterator<Item = Option<Value>>,
    inventory: impl FnOnce() -> Vec<Value>,
    host: &impl ProcessIdentity,
) -> bool {
    super::update_cmd_fleet_gatewayless::host_owes_no_gateway_restart(records, inventory, |row| {
        defer_serve(home, row, false, host)
    })
}

pub fn retain_receipt_manual_serves(
    home: &Path,
    receipt: &Value,
    host: &impl ProcessIdentity,
) -> Vec<Value> {
    let mut pending = Vec::new();
    for source in [
        &receipt["plan"]["runtimes"],
        &receipt["pending_manual_serves"],
        &receipt["carried_manual_serves"],
    ] {
        for row in source.as_array().into_iter().flatten() {
            if is_reminder_row(row)
                && !defer_serve(home, row, false, host)
                && !pending.contains(row)
            {
                pending.push(row.clone());
            }
        }
    }
    pending
}

pub fn pending_reminders(home: &Path, host: &impl ProcessIdentity) -> std::io::Result<Vec<Value>> {
    let dir = home.join("serve_restart_pending");
    let files = match std::fs::read_dir(dir) {
        Ok(files) => files,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut paths = Vec::new();
    for file in files {
        let file = file?;
        if file.file_type()?.is_file() && file.path().extension().is_some_and(|ext| ext == "json") {
            paths.push(file.path());
        }
    }
    paths.sort();
    let mut pending = Vec::new();
    for path in paths {
        let parsed = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(s.trim_start_matches('\u{feff}')).ok());
        if let Some(row) = parsed {
            if let (Some(id), Some(created)) = (pid(&row), row["create_time"].as_f64()) {
                if created > 0.0 && host.matches(id, Some(created)) == Some(false) {
                    if std::fs::remove_file(&path).is_ok() {
                        continue;
                    }
                } else if created > 0.0 {
                    pending.push(row);
                    continue;
                }
            }
        }
        pending.push(json!({"unverified":path.file_name().and_then(|n| n.to_str())}));
    }
    Ok(pending)
}

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        detail,
        kind,
        pid => "unknown",
        profile => "unknown",
        restart,
        supervisor,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Detail {
        create_time,
        systemd_scope,
    }
    Receipt {
        carried_manual_serves || [],
        pending_manual_serves || [],
        plan || {},
    }
    Runtime {
        detail,
        kind,
        pid,
        profile => "unknown",
        restart_via,
        supervisor,
    }
}

crate::native::inputs::required! {
    Detail {
        systemd_unit,
    }
    Row {
        create_time,
        detail,
        kind,
        pid,
        profile,
    }
    Runtime {
        detail,
        kind,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Plan {
        runtimes || [],
    }
}

crate::native::inputs::checks! {
    Row {
        supervisor_is_manual_serve ["supervisor"] eq => "manual-serve",
        supervisor_is_systemd ["supervisor"] eq => "systemd",
    }
    Runtime {
        restart_via_is_not_respawn_argv ["restart_via"] ne => "respawn-argv",
        supervisor_is_not_manual_serve ["supervisor"] ne => "manual-serve",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Gone;
    impl ProcessIdentity for Gone {
        fn matches(&self, _: u32, _: Option<f64>) -> Option<bool> {
            Some(false)
        }

        fn restart_commands(&self, _: &str, _: Option<&str>) -> Vec<String> {
            unreachable!()
        }
    }

    #[test]
    fn stale_identity_never_restarts_a_reused_pid() {
        let row = json!({"kind":"serve","supervisor":"manual-serve","restart_via":"respawn-argv",
            "pid":17,"detail":{"create_time":12.5}});
        assert!(defer_serve(Path::new("."), &row, false, &Gone));
        assert!(!defer_serve(Path::new("."), &row, true, &Gone));
        assert_eq!(timestamp_key(12.5), "0x1.9000000000000p+3");
    }
}
