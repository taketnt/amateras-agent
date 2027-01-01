//! Plan updates from one snapshot and re-check every candidate before publication.
use super::plugins_cmd_install::{adopted, PluginHost};
use super::plugins_cmd_update::update_one;
use super::plugins_updates::run_checks;
use serde_json::{json, Value};

#[derive(Default)]
pub struct UpdatePlan {
    pub movable: Vec<Value>,
    pub skipped: Vec<Value>,
    pub current: usize,
}

pub fn plan_update_all(rows: &[Value], installs: &Value) -> UpdatePlan {
    let mut plan = UpdatePlan::default();
    for row in rows {
        let Some(name) = row["name"].as_str().filter(|n| adopted(n)) else {
            continue;
        };
        let available = row["update_available"].as_bool();
        let reason = if !row["needs_fixing"].is_null() {
            "needs fixing"
        } else if row["held"] == true {
            "requires a compatible runtime"
        } else if installs[name]["pinned"] == true || installs[name]["held_with_ref"] == true {
            "pinned revision"
        } else if available == Some(true) {
            if matches!(row["class"].as_str(), Some("git" | "catalog")) {
                plan.movable.push(row.clone());
                continue;
            }
            "unmanaged distribution"
        } else if let Some(reason) = row["reason"].as_str().filter(|s| !s.is_empty()) {
            reason
        } else if available.is_none() {
            "unknown revision"
        } else {
            plan.current += 1;
            continue;
        };
        plan.skipped.push(json!({"name":name,"reason":reason}));
    }
    plan
}

pub fn cmd_update_all(host: &mut dyn PluginHost, args: &Value) -> Result<Value, &'static str> {
    if args["force"] == true {
        return Err("--force requires a single plugin");
    }
    let snapshot = host.snapshot()?;
    let plan = plan_update_all(&run_checks(&snapshot)?, &snapshot["installed"]);
    if args["yes"] != true && !plan.movable.is_empty() {
        return Ok(
            json!({"ok":false,"confirmation_required":true,"movable":plan.movable,
            "skipped":plan.skipped,"current":plan.current}),
        );
    }
    let mut outcomes = Vec::new();
    let mut failed = 0;
    for checked in plan.movable {
        let args = json!({"name":checked["name"]});
        match update_one(host, &args, Some(&checked)) {
            Ok(result) => outcomes.push(result),
            Err(_) => {
                failed += 1;
                outcomes.push(json!({"name":checked["name"],"status":"failed","ok":false}));
            }
        }
    }
    Ok(json!({"ok":failed == 0,"failed":failed,"outcomes":outcomes,
        "current":plan.current,"skipped":plan.skipped}))
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    UpdatePlan {
        movable => [],
        skipped => [],
        current => 0,
    }
}

pub fn lookup_update_kind(key: &str) -> Option<&'static str> {
    match key {
        "catalog" => Some("catalog re-pin"),
        "git" => Some("git pull"),
        _ => None,
    }
}

/// Compare the complete local target, including the reviewed manifest and
/// artifact digest. An earlier success in the batch can advance the overall
/// generation without changing this particular target.
#[derive(Debug, PartialEq, Eq)]
pub enum CandidateState {
    Ready,
    Current,
    Held,
    Changed,
}

pub fn candidate_state(initial: &Value, now: &Value, name: &str) -> CandidateState {
    use CandidateState::*;
    let before = &initial["installed"][name];
    let after = &now["installed"][name];
    let staged = &initial["staged"][name];
    if !before.is_object()
        || !after.is_object()
        || !staged.is_object()
        || super::plugins_cmd_install::snapshot_generation(now).is_err()
    {
        return Changed;
    }
    if after["held_with_ref"] == true || after["pinned"] == true {
        return Held;
    }
    if before == after && now["staged"][name] == *staged {
        return Ready;
    }
    if after["revision"].is_string()
        && after["revision"] == staged["revision"]
        && after["source"] == before["source"]
        && after["class"] == before["class"]
        && after["manifest"] == staged["manifest"]
        && after["owned"] == true
        && after["revoked"] == false
        && after["dirty"] == false
        && after["pinned"] == false
    {
        Current
    } else {
        Changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn separates_available_held_and_current() {
        let rows = [
            json!({"name":"exa","class":"catalog","update_available":true}),
            json!({"name":"line","class":"git","update_available":true}),
            json!({"name":"slack","class":"git","update_available":false}),
            json!({"name":"unselected","class":"git","update_available":true}),
        ];
        let plan = plan_update_all(&rows, &json!({"line":{"pinned":true}}));
        assert_eq!(plan.movable.len(), 1);
        assert_eq!(plan.skipped.len(), 1);
        assert_eq!(plan.current, 1);
    }
}
