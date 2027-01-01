//! Windows migration checks over supplied facts. No task, registry or file operations.
use serde_json::Value;
use std::collections::BTreeSet;

pub const DRIVEN: &[&str] = &["scheduled-task", "startup-folder", "manual"];

pub fn drop_launchers(
    rows: &[(u32, String)],
    parent: impl Fn(u32) -> Option<u32>,
) -> Vec<(u32, String)> {
    let parents: BTreeSet<_> = rows.iter().filter_map(|(pid, _)| parent(*pid)).collect();
    rows.iter()
        .filter(|(pid, _)| !parents.contains(pid))
        .cloned()
        .collect()
}

pub fn caller_refusal(caller: &Value) -> Option<&'static str> {
    if caller["elevated"] != false {
        return Some("requires a verified non-elevated desktop user");
    }
    if caller["session"].as_u64().unwrap_or(0) == 0 {
        return Some("interactive desktop session required");
    }
    None
}

pub fn sddl_grants_write(sddl: &str, user_sid: &str) -> bool {
    let Some((_, tail)) = sddl.split_once("D:") else {
        return false;
    };
    let mut allowed = false;
    for entry in tail.split("S:").next().unwrap_or("").split('(').skip(1) {
        let Some((ace, _)) = entry.split_once(')') else {
            return false;
        };
        let fields: Vec<_> = ace.split(';').collect();
        if fields.len() != 6 || !matches!(fields[0], "A" | "D") {
            return false;
        }
        if fields[5].is_empty()
            || (fields[5] != user_sid
                && !matches!(
                    fields[5],
                    "WD" | "S-1-1-0" | "AU" | "S-1-5-11" | "BU" | "S-1-5-32-545" | "IU" | "S-1-5-4"
                ))
        {
            continue;
        }
        let rights = fields[2];
        let writes = if let Some(hex) = rights.strip_prefix("0x") {
            let Ok(mask) = u32::from_str_radix(hex, 16) else {
                return false;
            };
            mask & 0x50000002 != 0
        } else {
            rights
                .as_bytes()
                .chunks_exact(2)
                .any(|r| matches!(r, b"GA" | b"GW" | b"FA" | b"FW"))
        };
        if writes {
            if fields[0] == "D" {
                return false;
            }
            if !fields[1].contains("IO") {
                allowed = true;
            }
        }
    }
    allowed
}

pub fn drive_kind<'a>(item: &'a Value, host: &Value) -> Result<&'a str, &'static str> {
    let kind = item["supervisor"].as_str().unwrap_or("");
    if !DRIVEN.contains(&kind) {
        return Err("unsupported Windows supervisor");
    }
    if let Some(reason) = caller_refusal(&host["caller"]) {
        return Err(reason);
    }
    if host["startup_inventory_complete"] != true || host["foreign_startup"] != false {
        return Err("Windows startup ownership cannot be established");
    }
    if item["pid"].as_u64().is_some_and(|n| n > 0)
        && (item["session"] != host["caller"]["session"] || item["elevated"] != false)
    {
        return Err("process belongs to another session or privilege level");
    }
    if kind == "scheduled-task"
        && (item["unit"].as_str().unwrap_or("").is_empty()
            || item["unit_path"].is_string()
            || item["task_writable"] != true)
    {
        return Err("no unique writable scheduled task");
    }
    if kind == "startup-folder"
        && (item["unit_path"].as_str().unwrap_or("").is_empty() || item["all_users"] != false)
    {
        return Err("no unique per-user startup entry");
    }
    Ok(kind)
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("PROGRAMDATA", InputType::Text, None)]
};

pub fn matches_actions_without_serving(value: &str) -> bool {
    matches!(value, "register" | "password")
}

pub fn matches_startup_suffixes(value: &str) -> bool {
    matches!(value, ".lnk" | ".cmd" | ".bat" | ".vbs" | ".ps1")
}

crate::native::patterns::compiled!(TASK_HEADER_PATTERN, r#"<!--\s*(\\[^>]*?)\s*-->"#);

crate::native::patterns::compiled!(XML_DECL_PATTERN, r#"<\?xml[^>]*\?>"#);

crate::native::patterns::compiled!(
    TASKS_OPEN_PATTERN,
    r#"\A(?:[\s\x{feff}]*(?:<\?xml[^>]*\?>\s*)?<Tasks\b[^>]*?(/?)>)"#
);

crate::native::patterns::compiled!(SHELL_OPERATOR_PATTERN, r#"([&|;<>]+)"#);

crate::native::patterns::compiled!(
    ACE_PATTERN,
    r#"\((A|D);[^;]*;([^;]*);[^;]*;[^;]*;([^;)]*)\)"#
);

crate::native::patterns::compiled!(
    TASK_COMMAND_PATTERN,
    r#"(?i)<Command>\s*\"?([^\"<]+?\.(?:vbs|cmd))\"?\s*</Command>"#
);

crate::native::inputs::fields! {
    @module runtime_inputs;
    Rec {
        pid,
        start_time,
        supervisor,
        unit,
        unit_file_state,
        unit_path,
    }
}

crate::native::inputs::required! {
    Rec {
        pid,
        supervisor,
        unit,
        unit_path,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Caller {
        elevated,
        session,
    }
    Proc {
        elevated,
        session,
    }
    Strings {
        args => "",
        relative,
    }
}

crate::native::inputs::checks! {
    Caller {
        has_elevated ["elevated"] truthy,
    }
    Proc {
        elevated_is_null ["elevated"] eq => null,
        has_elevated ["elevated"] truthy,
    }
    Rec {
        unit_file_state_is_disabled ["unit_file_state"] eq => "disabled",
        unit_file_state_is_not_disabled ["unit_file_state"] ne => "disabled",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn deny_takes_precedence() {
        assert!(sddl_grants_write("D:(A;;GW;;;AU)", "user"));
        assert!(!sddl_grants_write("D:(A;;GW;;;AU)(D;;GA;;;user)", "user"));
        assert!(caller_refusal(&json!({"session":0,"elevated":false})).is_some());
    }
}
