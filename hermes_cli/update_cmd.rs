//! Source update preflight. Only an explicit --check reads public GitHub metadata.
use super::{
    release_channels::{valid_branch, validate_name},
    subcommands::{_shared::Parsed, update},
    update_cmd_commit::tree_whole_at,
    update_cmd_git::{inspect_checkout, is_amateras_origin, is_object_id, stdout},
    update_cmd_maint::resolve_pre_update_backup_mode,
    update_contract::{evaluate_update_admission, Install},
    update_state_compat::check_state_compat_for_running_build,
};
use serde_json::{json, Value};
use std::path::Path;

fn compare_target(root: &Path, branch: &str, head: &str) -> Result<Value, String> {
    let origin = stdout(root, &["config", "--get-all", "remote.origin.url"])?;
    if origin.lines().count() != 1 || !is_amateras_origin(origin.trim()) {
        return Err("expected taketnt/amateras-agent as the checkout origin".into());
    }
    if !valid_branch(branch) || !is_object_id(head) {
        return Err("invalid comparison target".into());
    }
    let reference = format!("refs/remotes/origin/{branch}^{{commit}}");
    let target = stdout(root, &["rev-parse", "--verify", &reference])
        .map_err(|_| "no local tracking commit for this branch")?;
    let target = target.trim();
    if !is_object_id(target) {
        return Err("invalid tracking commit".into());
    }
    let shallow = stdout(root, &["rev-parse", "--is-shallow-repository"])?;
    if shallow.trim() != "false" && head != target {
        return Ok(json!({"target":target,"comparison":"shallow-history-unverified"}));
    }
    let range = format!("{head}...{target}");
    let counts = stdout(root, &["rev-list", "--left-right", "--count", &range])?;
    let mut fields = counts.split_whitespace();
    let mut count = || {
        fields
            .next()
            .and_then(|s| s.parse::<u64>().ok())
            .ok_or("invalid revision counts")
    };
    let ahead = count()?;
    let behind = count()?;
    if fields.next().is_some() {
        return Err("invalid revision counts".into());
    }
    let comparison = match (ahead, behind) {
        (0, 0) => "equal",
        (0, _) => "behind",
        (_, 0) => "ahead",
        _ => "diverged",
    };
    Ok(json!({"target":target,"comparison":comparison,"ahead":ahead,"behind":behind}))
}

pub fn landed_off_target(
    landed: &str,
    target: &str,
    merged: bool,
    ancestor: impl FnOnce(&str, &str) -> bool,
) -> Option<String> {
    if !is_object_id(landed) {
        return Some("an unreadable HEAD".into());
    }
    if landed == target || merged && ancestor(target, landed) {
        None
    } else {
        Some(landed.into())
    }
}

pub fn source_update_channel(args: &Value) -> Result<&str, &'static str> {
    if args["branch"].is_string() {
        return Ok("main");
    }
    validate_name(args["channel"].as_str().unwrap_or("main"))
}

pub fn update_plan(
    root: &Path,
    args: &Value,
    install: &Install<'_>,
    updates: &Value,
) -> Result<Value, String> {
    if let Some(refusal) = evaluate_update_admission(root, install, |_| String::new()) {
        return Err(refusal.message);
    }
    let channel = source_update_channel(args)?;
    if args["check"] != true && channel != "main" {
        return Err("offline preflight requires a source branch".into());
    }
    let branch = args["branch"].as_str().unwrap_or("main");
    if !valid_branch(branch) {
        return Err("invalid source branch".into());
    }
    let checkout = inspect_checkout(root)?;
    let head = checkout["head"]
        .as_str()
        .ok_or("missing checkout identity")?;
    if checkout["in_progress"] == true || checkout["conflicted"] == true {
        return Err("finish the current Git operation before updating".into());
    }
    if args["check"] == true {
        return super::source_check::check_checkout(root, head, branch, channel);
    }
    let comparison = compare_target(root, branch, head)?;
    let mode =
        resolve_pre_update_backup_mode(args["no_backup"] == true, args["backup"] == true, updates);
    let clean = tree_whole_at(&checkout, head) && checkout["dirty"] == false;
    let same_branch = checkout["branch"] == branch && checkout["detached"] == false;
    Ok(json!({
        "source":"local tracking refs only, remote freshness unverified",
        "checkout":checkout,"channel":channel,"branch":branch,"tracking":comparison,
        "backup":format!("{mode:?}").to_lowercase(),"same_branch":same_branch,
        "clean":clean,"applied":false,"remote_checked":false,
    }))
}

pub fn update_command(words: &[&str]) -> Result<(String, i32), String> {
    let args = match update::parse(words)? {
        Parsed::Help(help) => return Ok((help, 0)),
        Parsed::Args(args) => args,
    };
    let actions = ["plan", "check", "check_state_compat"];
    if actions.iter().filter(|&&key| args[key] == true).count() != 1 {
        return Err("select one operation: --plan, --check or --check-state-compat".into());
    }
    if [
        "gateway",
        "list_venv_holders",
        "yes",
        "keep_stash",
        "switch_branch",
        "force",
        "force_venv",
        "install_id",
        "no_gateway_restart",
    ]
    .iter()
    .any(|&key| args[key] == true)
        || !args["set_channel"].is_null()
        || args["branch"].is_string() && args["channel"].is_string()
        || args["no_backup"] == true && args["backup"] == true
    {
        return Err("unsupported or conflicting preflight options".into());
    }
    if args["check_state_compat"] == true {
        if words.len() != 2 {
            return Err("state compatibility checks the active profile only".into());
        }
        let home = crate::amateras_constants::get_amateras_home()?;
        let report = check_state_compat_for_running_build(&[("active".into(), home)]);
        let code = report.exit_code(None);
        return Ok((
            json!({"scope":"running build, active profile","status":format!("{:?}",report.status),
            "stop":report.stop_class()})
            .to_string(),
            code,
        ));
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let root = exe
        .ancestors()
        .skip(1)
        .find(|p| {
            p.join("Cargo.toml").is_file() && p.join("cli.rs").is_file() && p.join(".git").exists()
        })
        .ok_or("source checkout containing this executable not found")?;
    let result = update_plan(root, &args, &Install::default(), &Value::Null)?;
    Ok((result.to_string(), 0))
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("GIT_SSL_CAINFO", InputType::Text, None),
        Input::new("SSL_CERT_FILE", InputType::Text, None),
    ]
};

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct CheckoutPlan {
        auto_stash_ref: Option<String>,
        commit_count: i64,
        in_place_update: bool,
        parked_branch_switched: bool,
        prompt_for_restore: bool,
        switch_block_reason: Option<String>,
        upstream_checked: bool,
        pre_sync_sha: Option<String> => null,
        rollback_branch: Option<String> => null,
        switched_without_new_commits: bool => false,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct UpdateOptions {
        pre_update_version: serde_json::Value,
        gw_input_fn: serde_json::Value,
        assume_yes: bool,
        keep_stash: bool,
        switch_branch: bool,
        discard_local_changes: bool,
        no_gateway_restart: bool => false,
        force: bool => false,
    }
}

crate::native::inputs::fields! {
    Request {
        apply_mode => "git",
        completion_message,
        expected_sha,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        error,
        pm_receipt,
        receipt,
        windows_resume,
    }
}

pub const NETWORK_GIT_TIMEOUT_SECONDS: usize = 300;

crate::native::inputs::fields! {
    @module runtime_inputs;
    CompletionRequest {
        expected_sha,
        windows_resume,
    }
}

crate::native::inputs::required! {
    CompletionRequest {
        branch,
    }
    Request {
        channel_retirement,
        receipt,
        windows_resume,
    }
    Result {
        exit_code,
        receipt,
        windows_resume,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Parts {
        ensurepip ["ensurepip"],
        install ["install"],
        pip ["pip"],
    }
}

crate::native::inputs::edits! {
    ChildEnv {
        setdefault_pythonunbuffered insert ["PYTHONUNBUFFERED"] => "1",
    }
}

crate::native::inputs::assign! {
    CompletionRequest {
        set_branch ["branch"],
        set_completion_message ["completion_message"],
        set_expected_sha ["expected_sha"],
    }
    Request {
        set_completion_message ["completion_message"],
        set_receipt ["receipt"],
        set_windows_resume_settled ["windows_resume_settled"] => true,
    }
}

crate::native::inputs::checks! {
    Result {
        receipt_is_not_null ["receipt"] ne => null,
        receipt_is_null ["receipt"] eq => null,
        windows_resume_is_not_null ["windows_resume"] ne => null,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_branch_and_invalid_channel() {
        assert_eq!(
            source_update_channel(&json!({"branch":"topic","channel":"bad/"})),
            Ok("main")
        );
        assert!(source_update_channel(&json!({"channel":"bad/"})).is_err());
        assert!(update_command(&["update", "--force"]).is_err());
        assert!(update_command(&["update", "--check", "--plan"]).is_err());
    }

    #[test]
    fn merge_requires_target_ancestry() {
        let a = "a".repeat(40);
        let b = "b".repeat(40);
        assert_eq!(
            landed_off_target(&a, &b, true, |x, y| x == b && y == a),
            None
        );
        assert_eq!(
            landed_off_target(&a, &b, false, |_, _| panic!()),
            Some(a.clone())
        );
    }
}
