use super::{session_mutation_model::refuse_persistent, session_policy::*};
use serde_json::{json, Value};
use std::path::Path;

fn old(prepared: &Value) -> PolicyResult<Value> {
    restore_policy(&prepared["snapshot"]["receipt"]["policy"])
}
pub fn prepare_reasoning(
    payload: &Value,
    prepared: &Value,
    profile: &Value,
    persistent: bool,
) -> PolicyResult<Value> {
    let mut policy = old(prepared)?;
    let mut cfg = decode(&policy, "config_json")?;
    match payload.get("effort").ok_or("invalid_params")? {
        Value::Null => unpin_reasoning(
            &mut cfg,
            if policy["ignore_user_config"] == true {
                &Value::Null
            } else {
                profile
            },
        )?,
        Value::String(effort) => {
            refuse_persistent(effort, persistent)?;
            pin_reasoning_effort(&mut cfg, effort, true)?;
        }
        _ => return Err("invalid_params"),
    }
    policy["config_json"] = json!(cfg.to_string());
    let mut out = prepared.clone();
    out["policy"] = policy;
    Ok(out)
}
pub fn prepare_workspace(
    payload: &Value,
    prepared: &Value,
    home: &Path,
    base: &Path,
    probe: impl FnOnce(&Path) -> PolicyResult<(Option<String>, Option<String>)>,
) -> PolicyResult<Value> {
    let mut policy = old(prepared)?;
    let raw = payload["cwd"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("invalid_params")?;
    let cwd = if raw == "~" {
        home.to_owned()
    } else if let Some(rest) = raw.strip_prefix("~/") {
        home.join(rest)
    } else {
        base.join(raw)
    };
    let cwd = cwd.canonicalize().map_err(|_| "invalid_params")?;
    if !cwd.is_dir() {
        return Err("invalid_params");
    }
    let (branch, root) = probe(&cwd)?;
    let mut terminal = decode(&policy, "terminal_json")?;
    terminal["TERMINAL_CWD"] = json!(cwd);
    policy["cwd"] = json!(cwd);
    policy["terminal_json"] = json!(terminal.to_string());
    let mut out = prepared.clone();
    out["policy"] = policy;
    out["git"] = json!({"branch":branch,"root":root});
    Ok(out)
}
pub fn prepare_edit_policy(payload: &Value, prepared: &Value) -> PolicyResult<Value> {
    let mut policy = old(prepared)?;
    let pick = payload["policy"]
        .as_str()
        .filter(|s| EDIT_APPROVAL_POLICIES.contains(s))
        .ok_or("invalid_params")?;
    if policy["source"] != "acp" {
        return Err("invalid_params");
    }
    if policy["edit_approval_policy"] == pick {
        return Ok(json!({"status":"noop","edit_approval_policy":pick}));
    }
    policy["edit_approval_policy"] = json!(pick);
    let mut out = prepared.clone();
    out["policy"] = policy;
    Ok(out)
}
pub fn apply_pending_workspace(
    pending: &mut Option<String>,
    write: impl FnOnce(&str) -> PolicyResult<()>,
) -> PolicyResult<()> {
    let Some(cwd) = pending.take() else {
        return Ok(());
    };
    let result = write(&cwd);
    if matches!(result, Err("session_busy" | "unknown_execution")) {
        *pending = Some(cwd);
    }
    result
}

crate::native::inputs::required! {
    Payload {
        cwd,
        effort,
        policy,
    }
    Prepared {
        snapshot,
    }
}

crate::native::inputs::assign! {
    Terminal {
        set_terminal_cwd ["TERMINAL_CWD"],
    }
}
