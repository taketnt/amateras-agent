//! Explicit update checks. Do not send unpushed local revisions to the API.
use super::{
    github_api::Reader,
    release_channels::{require_commit, valid_branch},
    source_releases::resolve_source_release,
    update_cmd_git::{head_and_branch, is_amateras_origin, stdout},
};
use serde_json::{json, Value};
use std::path::Path;

pub fn cached_status<'a>(cache: &'a Value, identity: &Value, now: f64) -> Option<&'a Value> {
    let status = &cache["status"];
    let age = now - cache["ts"].as_f64()?;
    let failed = status["error"].as_str().is_some_and(|s| !s.is_empty());
    let ttl = if failed { 3600.0 } else { 86400.0 };
    (cache["identity"] == *identity && status["supported"] == true && (0.0..ttl).contains(&age))
        .then_some(status)
}

fn branch_tip(reader: &mut impl Reader, branch: &str) -> Result<String, String> {
    if !valid_branch(branch) {
        return Err("invalid source branch".into());
    }
    let data = reader.get(&format!("git/ref/heads/{branch}"))?;
    if data["ref"] != format!("refs/heads/{branch}") || data["object"]["type"] != "commit" {
        return Err("wrong remote branch".into());
    }
    data["object"]["sha"]
        .as_str()
        .filter(|s| require_commit(s))
        .map(str::to_owned)
        .ok_or_else(|| "missing published branch commit".to_owned())
}

fn commits(data: &Value) -> Vec<Value> {
    data["commits"].as_array().into_iter().flatten().rev().filter_map(|entry|{
        let sha=entry["sha"].as_str().filter(|s|require_commit(s))?;
        let commit=&entry["commit"];
        let summary=commit["message"].as_str().unwrap_or("").lines().next().unwrap_or("");
        let at=commit["committer"]["date"].as_str().and_then(crate::cron::jobs_time::parse_aware)
            .unwrap_or(0.0)*1000.0;
        Some(json!({"sha":sha,"summary":summary,"author":commit["author"]["name"].as_str().unwrap_or(""),
            "at":at as i64}))
    }).collect()
}

pub fn check_for_updates(
    reader: &mut impl Reader,
    head: &str,
    public_head: bool,
    branch: &str,
    channel: &str,
) -> Result<Value, String> {
    if !require_commit(head) {
        return Err("unsupported checkout revision".into());
    }
    let (tag, target) = match channel {
        "main" => (None, branch_tip(reader, branch)?),
        "stable" | "canary" => {
            let (tag, commit) = resolve_source_release(reader, channel)?;
            (Some(tag), commit)
        }
        _ => return Err("unknown update channel".into()),
    };
    let mut result = json!({"supported":true,"branch":if tag.is_none(){Some(branch)}else{None},
        "channel":channel,"tag":tag,"targetSha":target,"remote_checked":true,"applied":false,
        "updateAvailable":null,"behind":null,"commits":[]});
    if head == target {
        result["behind"] = json!(0);
        result["updateAvailable"] = json!(false);
    } else if public_head {
        let data = reader.get(&format!("compare/{head}...{target}"))?;
        if data["base_commit"]["sha"] != head {
            return Err("comparison base mismatch".into());
        }
        let behind = data["ahead_by"]
            .as_u64()
            .ok_or("missing comparison count")?;
        let ahead = data["behind_by"]
            .as_u64()
            .ok_or("missing comparison count")?;
        result["behind"] = json!(behind);
        result["ahead"] = json!(ahead);
        result["updateAvailable"] = json!(behind > 0);
        if behind > 0 {
            result["commits"] = Value::Array(commits(&data));
        }
    } else {
        result["message"] =
            json!("different target, local revision not confirmed on origin; comparison skipped");
    }
    Ok(result)
}

pub fn check_checkout(
    root: &Path,
    head: &str,
    branch: &str,
    channel: &str,
) -> Result<Value, String> {
    let origin = stdout(root, &["config", "--get-all", "remote.origin.url"])?;
    if origin.lines().count() != 1 || !is_amateras_origin(origin.trim()) {
        return Err("source checks require taketnt/amateras-agent as origin".into());
    }
    if !require_commit(head) {
        return Err("unrecognized checkout revision".into());
    }
    let tracked = stdout(
        root,
        &[
            "for-each-ref",
            "--format=%(objectname)",
            "refs/remotes/origin/",
        ],
    )?;
    let public_head = tracked.lines().any(|line| line.trim() == head);
    let result = check_for_updates(
        &mut super::github_api::PublicReader,
        head,
        public_head,
        branch,
        channel,
    )?;
    if head_and_branch(root)?.0 != head {
        return Err("checkout changed during update check".into());
    }
    Ok(result)
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("AMATERAS_REVISION", InputType::Text, None)]
};

crate::hermes_cli::config::readers! {
    DesktopConfig {
        branch,
    }
    ProfileConfig {
        updates_check ["updates", "check"],
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct Checkout {
        root: std::path::PathBuf,
        git: String,
        embedded: Option<String>,
        head: Option<String>,
        current_branch: Option<String>,
        origin: String,
        repository: Option<String>,
        dirty: bool,
    }
}

crate::native::inputs::fields! {
    Payload {
        ahead_by,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        commit || {},
        sha,
    }
    Result {
        channel,
        target_sha ["targetSha"],
        update_available ["updateAvailable"],
    }
    Status {
        error,
    }
}

pub const UPDATE_CHECK_CACHE_SECONDS: usize = 24 * 3600;
pub const UPDATE_CHECK_FAILURE_CACHE_SECONDS: usize = 3600;
pub const RUNTIME_LOOKUP_SECONDS: f64 = 8.0;
pub const GUARD_BUDGET_SECONDS: f64 = 5.0;
pub const MIN_PROBE_SECONDS: f64 = 0.25;

crate::native::inputs::fields! {
    @module runtime_inputs;
    ProfileConfig {
        updates || {},
    }
    Stamp {
        payload,
        source,
        update_mechanism ["updateMechanism"],
    }
}

crate::native::inputs::required! {
    Cached {
        status,
    }
    Entry {
        sha,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Result {
        error ["error"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cached {
        channel,
        identity,
        retry_at ["retryAt"],
        ts,
    }
    Commit {
        committer || {},
        message => "",
    }
    DesktopConfig {
        branch,
    }
    Tree {
        tree,
        truncated,
    }
}

crate::native::inputs::edits! {
    Result {
        pop_branch remove ["branch"] => null,
    }
}

crate::native::inputs::assign! {
    Result {
        set_ahead_of_release ["aheadOfRelease"],
        set_branch ["branch"],
        set_channel ["channel"],
        set_channel_selectable ["channelSelectable"] => true,
        set_commits ["commits"],
        set_fetched_at ["fetchedAt"],
        set_retirement ["retirement"],
        set_rollback ["rollback"],
    }
}

crate::native::inputs::checks! {
    Cached {
        has_channel ["channel"] truthy,
    }
    Result {
        has_channel ["channel"] truthy,
        has_update_available ["updateAvailable"] truthy,
    }
    Stamp {
        source_is_commit_build ["source"] eq => "commit-build",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Mock(usize);
    impl Reader for Mock {
        fn get(&mut self, path: &str) -> Result<Value, String> {
            self.0 += 1;
            if path == "git/ref/heads/main" {
                return Ok(
                    json!({"ref":"refs/heads/main","object":{"type":"commit","sha":"a".repeat(40)}}),
                );
            }
            assert!(path.starts_with("compare/"));
            Ok(json!({"base_commit":{"sha":"b".repeat(40)},"ahead_by":3,"behind_by":1}))
        }
    }
    #[test]
    fn private_head_is_never_sent_for_comparison() {
        let mut reader = Mock(0);
        let result =
            check_for_updates(&mut reader, &"b".repeat(40), false, "main", "main").unwrap();
        assert!(result["updateAvailable"].is_null());
        assert_eq!(reader.0, 1);
    }
    #[test]
    fn ahead_on_remote_means_behind_locally() {
        let result =
            check_for_updates(&mut Mock(0), &"b".repeat(40), true, "main", "main").unwrap();
        assert_eq!(result["behind"], 3);
        assert_eq!(result["ahead"], 1);
    }
    #[test]
    fn failure_cache_expires_first() {
        let cache = json!({"ts":100,"identity":"a","status":{"supported":true,"error":"timeout"}});
        assert!(cached_status(&cache, &json!("a"), 109.0).is_some());
        assert!(cached_status(&cache, &json!("a"), 3700.0).is_none());
    }
}
