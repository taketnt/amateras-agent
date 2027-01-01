//! Plan update checks from validated local repository observations.
//! No git subprocess, download, or checkout is started here.
use super::{
    update_channel::{rides_default_channel, tag_kind, validate_name},
    update_cmd_common::{record_stop, Receipt},
    update_downgrade_guard::{would_refuse, ProfileStore, TargetEvidence},
};
use serde_json::{json, Value};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Branch(String),
    Current,
    Available(Option<u64>),
    NewerCheckout,
    Held,
}

fn sha(value: &str) -> bool {
    value.len() == 40 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

fn branch_name(value: &str) -> Result<&str, String> {
    if value.is_empty()
        || value.starts_with('-')
        || value.contains("..")
        || value.ends_with('.')
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._/-".contains(&b))
        || value
            .split('/')
            .any(|s| s.is_empty() || s.starts_with('.') || s.ends_with(".lock"))
    {
        return Err("Invalid branch".into());
    }
    Ok(value)
}

pub fn tracking_refspec(remote: &str, branch: &str) -> Result<String, String> {
    if !matches!(remote, "origin" | "upstream") {
        return Err("Unknown remote".into());
    }
    branch_name(branch)?;
    Ok(format!(
        "+refs/heads/{branch}:refs/remotes/{remote}/{branch}"
    ))
}

/// A caller must separately approve each remote and validate its configured URL.
pub fn fetch_compare_branch(
    branch: &str,
    upstream_available: bool,
) -> Result<Vec<(String, String)>, String> {
    let mut plans = Vec::new();
    if branch == "main" && upstream_available {
        plans.push((
            tracking_refspec("upstream", branch)?,
            format!("upstream/{branch}"),
        ));
    }
    plans.push((
        tracking_refspec("origin", branch)?,
        format!("origin/{branch}"),
    ));
    Ok(plans)
}

pub fn fetch_release_tag(request: &Value, present: bool) -> Result<Option<String>, String> {
    if present || request["release_tag"].is_null() {
        return Ok(None);
    }
    let tag = request["release_tag"].as_str().ok_or("Invalid tag")?;
    if tag_kind(tag) != Some("stable") {
        return Err("Expected stable release tag".into());
    }
    Ok(Some(format!("refs/tags/{tag}:refs/tags/{tag}")))
}

pub fn report_shallow_verdict(head: &str, target: &str, behind: Option<u64>) -> Verdict {
    if (!head.trim().is_empty() && head.trim() == target.trim()) || behind == Some(0) {
        Verdict::Current
    } else {
        Verdict::Available(behind)
    }
}

pub fn report_rev_list_verdict(count: &str) -> Result<Verdict, String> {
    let behind = count
        .trim()
        .parse::<u64>()
        .map_err(|_| "Invalid commit count")?;
    Ok(report_shallow_verdict("", "", Some(behind)))
}

pub fn hold_channel_release_behind_runtime(
    profiles: &[ProfileStore],
    evidence: TargetEvidence,
    head: &str,
) -> Result<Option<String>, String> {
    if !would_refuse(profiles, evidence)? {
        return Ok(None);
    }
    if !sha(head) {
        return Err("Cannot identify the current build".into());
    }
    Ok(Some(head.to_owned()))
}

pub fn channel_compare_branch(
    target: &Value,
    head: &str,
    ancestor_of_head: bool,
    profiles: &[ProfileStore],
    evidence: TargetEvidence,
) -> Result<Verdict, String> {
    let commit = target["commit"].as_str().unwrap_or_default();
    if commit.is_empty() {
        let branch = branch_name(target["branch"].as_str().ok_or("Missing branch")?)?;
        return Ok(Verdict::Branch(branch.into()));
    }
    if !sha(commit) {
        return Err("Invalid commit".into());
    }
    if target["ahead"] == true || head == commit {
        return Ok(Verdict::Current);
    }
    if would_refuse(profiles, evidence)? {
        return Ok(Verdict::Held);
    }
    Ok(if ancestor_of_head {
        Verdict::NewerCheckout
    } else {
        Verdict::Available(None)
    })
}

pub struct Selection<'a> {
    pub channel: &'a str,
    pub explicit_channel: bool,
    pub branch: Option<&'a str>,
    pub original: &'a Value,
    pub stamp: &'a Value,
    pub official: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub struct ApplyTarget {
    pub reference: String,
    pub expected_sha: Option<String>,
    pub ahead: bool,
    pub repository: Option<String>,
}

/// Resolve previously supplied source metadata. The result is only a proposal,
/// and still requires runtime compatibility, update admission and user approval.
pub fn select_apply_target(
    request: &mut Value,
    selection: Selection<'_>,
    resolve_cached: impl FnOnce(&str, bool) -> Result<Value, String>,
    receipt: Option<&mut dyn Receipt>,
) -> Result<ApplyTarget, String> {
    let mut next = request.clone();
    let fields = next.as_object_mut().ok_or("Invalid update request")?;
    for key in [
        "expected_sha",
        "release_tag",
        "branch",
        "channel_retirement",
    ] {
        fields.remove(key);
    }
    if let Some(branch) = selection.branch {
        let name = branch_name(branch)?;
        next["branch"] = name.into();
        *request = next;
        return Ok(ApplyTarget {
            reference: format!("origin/{name}"),
            expected_sha: None,
            ahead: false,
            repository: None,
        });
    }
    let selected = validate_name(selection.channel)?;
    let forward = rides_default_channel(
        selection.original,
        selected,
        selection.stamp,
        selection.official,
    );
    let target = resolve_cached(selected, forward).inspect_err(|_| {
        record_stop(receipt, "channel_unresolved", None);
    })?;
    let channel = validate_name(target["channel"].as_str().ok_or("Missing channel")?)?;
    let repo = target["repository"]
        .as_str()
        .ok_or("Missing source repository")?;
    if !repo.eq_ignore_ascii_case("taketnt/amateras-agent") {
        return Err("Unexpected source repository".into());
    }
    if target["retired"] == true
        && !selection.explicit_channel
        && selection.original["channel"].as_str().unwrap_or("main") == selected
    {
        next["channel_retirement"] = json!({"original":selection.original,"destination":channel});
    }
    let commit = target["commit"].as_str().unwrap_or_default();
    let mut result = ApplyTarget {
        reference: String::new(),
        expected_sha: None,
        ahead: false,
        repository: Some(repo.into()),
    };
    if commit.is_empty() {
        let branch = branch_name(target["branch"].as_str().ok_or("Missing source branch")?)?;
        next["branch"] = branch.into();
        result.reference = format!("origin/{branch}");
    } else {
        if !sha(commit) {
            return Err("Invalid source commit".into());
        }
        result.reference = commit.into();
        result.expected_sha = Some(commit.into());
        result.ahead = target["ahead"] == true;
        next["expected_sha"] = commit.into();
        if channel == "stable" && !result.ahead {
            if let Some(version) = target["version"].as_str().filter(|s| !s.is_empty()) {
                let tag = format!("v{version}");
                if tag_kind(&tag) != Some("stable") {
                    return Err("Invalid release version".into());
                }
                next["release_tag"] = tag.into();
            }
        }
    }
    *request = next;
    Ok(result)
}

crate::native::inputs::fields! {
    Kwargs {
        creationflags => 0,
    }
    Request {
        release_tag,
    }
}

crate::native::inputs::required! {
    Request {
        home,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Original {
        channel => "main",
    }
}

crate::native::inputs::assign! {
    Kwargs {
        set_creationflags ["creationflags"],
    }
    Request {
        set_branch ["branch"],
        set_channel_retirement ["channel_retirement"],
        set_expected_sha ["expected_sha"],
        set_release_tag ["release_tag"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_refspec_and_unknown_history() {
        assert!(tracking_refspec("origin", "bad:ref").is_err());
        assert_eq!(fetch_compare_branch("main", true).unwrap().len(), 2);
        assert_eq!(
            report_shallow_verdict("a", "b", None),
            Verdict::Available(None)
        );
        assert_eq!(report_rev_list_verdict("0\n").unwrap(), Verdict::Current);
    }

    #[test]
    fn retirement_carries_original_record_and_resets_stale_target() {
        let mut request = json!({"branch":"old"});
        let row = json!({"channel":"qa"});
        let selection = Selection {
            channel: "qa",
            explicit_channel: false,
            branch: None,
            original: &row,
            stamp: &Value::Null,
            official: true,
        };
        let result = select_apply_target(
            &mut request,
            selection,
            |_, forward| {
                assert!(!forward);
                Ok(
                    json!({"channel":"stable","repository":"taketnt/amateras-agent",
                "retired":true,"commit":"a".repeat(40),"version":"1.2.3"}),
                )
            },
            None,
        )
        .unwrap();
        assert_eq!(result.reference, "a".repeat(40));
        assert!(request.get("branch").is_none());
        assert_eq!(request["release_tag"], "v1.2.3");
        assert_eq!(request["channel_retirement"]["original"], row);
    }
}
