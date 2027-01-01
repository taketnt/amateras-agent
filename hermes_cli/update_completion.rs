//! Reconcile an explicitly initiated completion with the run that requested it.
use super::update_receipt::{is_update_receipt, persist, read_run_record, UpdateReceipt};
use serde_json::{json, Value};
use std::{io, path::Path};

pub fn exit_status(code: i32) -> i32 {
    if code < 0 {
        128_i32.saturating_sub(code)
    } else {
        code
    }
}

pub fn validate_completion(
    id: &str,
    process_status: i32,
    result: &Value,
) -> Result<(), &'static str> {
    let code = exit_status(process_status);
    if id.is_empty() || result["schema"] != 1 || result["update_id"] != id {
        return Err("completion identity mismatch");
    }
    if result["exit_code"] != code {
        return Err("completion status mismatch");
    }
    let row = &result["receipt"];
    if row.is_null() {
        return if code == 0 {
            Err("missing terminal receipt")
        } else {
            Ok(())
        };
    }
    if !is_update_receipt(row)
        || row["update_id"] != id
        || row["finished_at"].as_str().is_none_or(|ts| ts.is_empty())
        || !matches!(
            row["outcome"].as_str(),
            Some("success" | "partial" | "failed" | "interrupted" | "refused")
        )
        || (code == 0) != (row["outcome"] == "success")
    {
        return Err("receipt does not attest this result");
    }
    Ok(())
}

pub fn bootstrap_result(id: &str, code: i32, receipt: Value, pm: Value) -> Value {
    json!({"schema":1,"update_id":id,"exit_code":code,"receipt":receipt,
           "windows_resume":null,"pm_receipt":pm})
}

/// Only after checkout commit and child termination, with the owner's lease held.
/// A terminal child receipt wins over the parent snapshot even if its reply was lost.
pub fn settle_lost_completion(
    root: &Path,
    request: &Value,
    reason: &str,
    at: &str,
    post: Value,
    arm_completion: impl FnOnce() -> io::Result<()>,
) -> io::Result<Value> {
    let id = request["receipt"]["update_id"]
        .as_str()
        .ok_or(io::ErrorKind::InvalidInput)?;
    let previous = read_run_record(root, id)
        .map(|(_, data)| data)
        .unwrap_or_else(|| request["receipt"].clone());
    let receipt = if previous["finished_at"].is_null() {
        let mut run = UpdateReceipt::resume(id, previous)?;
        if arm_completion().is_err() {
            run.step(
                "arm_completion",
                false,
                "Could not persist pending work",
                at,
            );
        }
        run.followup("completion", reason, at);
        if let Some(msg) = request["completion_message"]
            .as_str()
            .filter(|s| !s.is_empty() && !s.starts_with('✓'))
        {
            run.user_action("stash", msg);
        }
        let terminal = run.finalize("success", at, post)?;
        persist(root, &terminal)?;
        terminal
    } else {
        previous
    };
    let code = match receipt["outcome"].as_str() {
        Some("interrupted") => 130,
        Some("success") => 0,
        _ => 1,
    };
    let result = bootstrap_result(id, code, receipt, Value::Null);
    validate_completion(id, code, &result).map_err(|_| io::ErrorKind::InvalidData)?;
    Ok(result)
}

crate::native::inputs::fields! {
    Request {
        desktop,
        gateway_mode,
        no_gateway_restart => false,
        pm_receipt,
        stdout_isatty => false,
        windows_resume,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        receipt,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    PlanData {
        runtimes => [],
    }
    Receipt {
        finished_at,
        outcome,
        update_id,
    }
    TerminalReceipt {
        outcome,
    }
}

crate::native::inputs::required! {
    Data {
        update_id,
    }
    Request {
        assume_yes,
        branch,
        bytecode_cache,
        desktop,
        gateway_mode,
        home,
        plan,
        pre_update_version,
        receipt,
        schema,
        sibling_snapshots,
        snapshot_id,
        source,
        windows_resume,
    }
    Result {
        exit_code,
        schema,
        update_id,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Mark {
        name,
    }
}

crate::native::inputs::assign! {
    Request {
        set_bytecode_cache ["bytecode_cache"],
        set_pm_receipt ["pm_receipt"],
        set_receipt ["receipt"],
    }
}

crate::native::inputs::checks! {
    Receipt {
        outcome_is_success ["outcome"] eq => "success",
    }
    Request {
        has_desktop ["desktop"] truthy,
        has_gateway_mode ["gateway_mode"] truthy,
    }
    TerminalReceipt {
        outcome_is_success ["outcome"] eq => "success",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn require_agreement_on_process_and_run() {
        let receipt = json!({"update_id":"r","finished_at":"now","outcome":"success"});
        let mut result = bootstrap_result("r", 0, receipt, Value::Null);
        assert!(validate_completion("r", 0, &result).is_ok());
        assert!(validate_completion("x", 0, &result).is_err());
        assert!(validate_completion("r", -9, &result).is_err());
        result["receipt"] = Value::Null;
        assert!(validate_completion("r", 0, &result).is_err());
        assert_eq!(exit_status(-9), 137);
    }

    #[test]
    fn owed_user_action_survives_lost_reply() -> io::Result<()> {
        let root =
            std::env::temp_dir().join(format!("amateras-lost-completion-{}", std::process::id()));
        fs::create_dir(&root)?;
        let run = UpdateReceipt::begin("a1", "2026-01-01T12:30:00Z", json!({}))?;
        let req = json!({"receipt":run.data(),"completion_message":"Review parked changes"});
        let result = settle_lost_completion(&root, &req, "lost", "now", json!({}), || Ok(()))?;
        assert_eq!(result["exit_code"], 1);
        assert_eq!(result["receipt"]["outcome"], "partial");
        let again = settle_lost_completion(&root, &req, "retry", "later", json!({}), || panic!())?;
        assert_eq!(result, again);
        fs::remove_dir_all(root)
    }

    use std::fs;
}
