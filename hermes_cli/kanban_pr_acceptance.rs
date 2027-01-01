//! Evidence is read by an explicitly approved host in the assignee's scope.
//! No subprocess, environment credential lookup or implicit network client.
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashSet};

fn valid_repo(repo: &str) -> bool {
    let Some((owner, name)) = repo.split_once('/') else {
        return false;
    };
    [owner, name].iter().all(|s| {
        !matches!(*s, "" | "." | "..")
            && s.bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.'))
    })
}
pub fn parse_pr(url: &str) -> Option<(&str, &str)> {
    let (repo, n) = url
        .strip_prefix("https://github.com/")?
        .split_once("/pull/")?;
    (valid_repo(repo)
        && !n.is_empty()
        && !n.starts_with('0')
        && n.bytes().all(|b| b.is_ascii_digit()))
    .then_some((repo, n))
}
pub fn validate_contract(value: Option<&str>) -> Result<&str, &'static str> {
    let s = value.unwrap_or("local-only");
    if s == "local-only" || valid_repo(s) || parse_pr(s).is_some() {
        Ok(s)
    } else {
        Err("completion_contract must be local-only, OWNER/REPO, or an exact GitHub PR URL")
    }
}
#[derive(Debug, Clone, Copy)]
pub enum Failure {
    Auth,
    Infra,
}
type Evidence<T> = Result<T, Failure>;
/// Must refuse unresolved profiles and return all pages for paginated queries.
/// Endpoints are relative to github.com. Returned errors contain no host logs.
pub trait GitHub {
    fn api(
        &mut self,
        assignee: Option<&str>,
        endpoint: &str,
        query: Option<&str>,
        paginate: bool,
        timeout_seconds: u32,
    ) -> Evidence<Value>;
}
fn quote(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}
fn string(v: &Value) -> Evidence<&str> {
    v.as_str().ok_or(Failure::Infra)
}
fn array(v: &Value) -> Evidence<&[Value]> {
    v.as_array().map(Vec::as_slice).ok_or(Failure::Infra)
}
fn pin(v: &Value) -> Evidence<Option<i64>> {
    if v.is_null() {
        Ok(None)
    } else {
        v.as_i64().map(Some).ok_or(Failure::Infra)
    }
}
pub fn classify(check: &Value, sha: &str, outcome: Option<&str>, is_run: bool) -> &'static str {
    if check.get("head_sha").unwrap_or(&check["sha"]) != sha {
        return "stale";
    }
    if is_run && check["status"] != "completed" {
        return "pending";
    }
    match outcome {
        Some("success") => "success",
        Some("failure") => "failure",
        Some("pending") => "pending",
        _ => "infra",
    }
}
pub fn collect_acceptance(
    host: &mut dyn GitHub,
    contract: &str,
    published: Option<&str>,
    assignee: Option<&str>,
) -> Value {
    let mut r = json!({"ok":false,"classification":"missing","head_sha":null,"pr_url":published,"checks":[],
        "recovery":"Fix required failures, rerun infrastructure checks or wait, then retry completion. Use kanban_block if human input is needed; receipts remain on the task event log."});
    let declared = parse_pr(contract).is_some();
    let url = if declared {
        contract
    } else {
        published.unwrap_or_default()
    };
    let Some((repo, num)) = parse_pr(url).filter(|(repo, _)| {
        if declared {
            !published.is_some_and(|s| !s.is_empty() && s != contract)
        } else {
            *repo == contract
        }
    }) else {
        r["detail"] =
            json!("Supply metadata.published_pr matching the persisted completion contract.");
        return r;
    };
    r["pr_url"] = json!(url);
    match collect(host, assignee, repo, num, &mut r) {
        Ok(()) => {}
        Err(Failure::Auth) => {
            r["classification"] = json!("auth");
            r["detail"]=json!("GitHub refused the acceptance read. Check the assigned profile's access to the repository and retry completion.");
        }
        Err(Failure::Infra) => {
            r["classification"] = json!("infra");
            r["detail"] = json!(
                "GitHub acceptance evidence unavailable or incomplete. Check API access and retry."
            );
        }
    }
    r
}
fn collect(
    host: &mut dyn GitHub,
    assignee: Option<&str>,
    repo: &str,
    num: &str,
    r: &mut Value,
) -> Evidence<()> {
    let mut api = |path: &str, q: Option<&str>, pages: bool| -> Evidence<Value> {
        let v = host.api(assignee, path, q, pages, 30)?;
        if v.get("errors")
            .is_some_and(|e| !e.is_null() && !e.as_array().is_some_and(Vec::is_empty))
        {
            return Err(Failure::Infra);
        }
        Ok(v)
    };
    let (owner, name) = repo.split_once('/').ok_or(Failure::Infra)?;
    let q=format!("{{repository(owner:\"{owner}\",name:\"{name}\"){{pullRequest(number:{num}){{headRefOid baseRefName state baseRef{{branchProtectionRule{{requiredStatusChecks{{context app{{databaseId}}}}}}}}}}}}}}");
    let graph = api("graphql", Some(&q), false)?;
    let repository = graph["data"].get("repository").ok_or(Failure::Infra)?;
    if repository.is_null() {
        return Err(Failure::Auth);
    }
    let pr = &repository["pullRequest"];
    let sha = string(&pr["headRefOid"])?;
    let branch = string(&pr["baseRefName"])?;
    r["head_sha"] = json!(sha);
    if sha.len() != 40
        || !sha
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        || !matches!(pr["state"].as_str(), Some("OPEN" | "MERGED"))
    {
        return Err(Failure::Infra);
    }
    let mut required = BTreeSet::new();
    if let Some(items) = pr["baseRef"]["branchProtectionRule"].get("requiredStatusChecks") {
        for item in array(items)? {
            required.insert((
                string(&item["context"])?.to_owned(),
                pin(&item["app"]["databaseId"])?,
            ));
        }
    }
    let rules = api(
        &format!("repos/{repo}/rules/branches/{}?per_page=100", quote(branch)),
        None,
        true,
    )?;
    for page in array(&rules)? {
        for rule in array(page)? {
            if string(&rule["type"])? == "required_status_checks" {
                for item in array(&rule["parameters"]["required_status_checks"])? {
                    required.insert((
                        string(&item["context"])?.to_owned(),
                        pin(&item["integration_id"])?,
                    ));
                }
            }
        }
    }
    let mut required = required.into_iter().collect::<Vec<_>>();
    required.sort_by_key(|(c, p)| {
        format!(
            "('{c}', {})",
            p.map(|x| x.to_string()).unwrap_or_else(|| "None".into())
        )
    });
    r["required"] = Value::Array(
        required
            .iter()
            .map(|(context, id)| json!({"context":context,"app_id":id}))
            .collect(),
    );
    if required.is_empty() {
        r["detail"]=json!("No repository-required checks are configured; explicitly use a local-only contract for non-CI tasks.");
        return Ok(());
    }
    let pages = api(
        &format!("repos/{repo}/commits/{sha}/check-runs?per_page=100&filter=latest"),
        None,
        true,
    )?;
    let total = pages[0]["total_count"].as_u64().ok_or(Failure::Infra)?;
    let mut ids = HashSet::new();
    let mut runs = vec![];
    for page in array(&pages)? {
        for check in array(&page["check_runs"])? {
            ids.insert(check["id"].as_u64().ok_or(Failure::Infra)?);
            string(&check["name"])?;
            runs.push(check);
        }
    }
    if ids.len() as u64 != total {
        return Err(Failure::Infra);
    }
    let pages = api(
        &format!("repos/{repo}/commits/{sha}/statuses?per_page=100"),
        None,
        true,
    )?;
    let mut statuses = vec![];
    for page in array(&pages)? {
        for status in array(page)? {
            string(&status["context"])?;
            let id = status["id"].as_u64().ok_or(Failure::Infra)?;
            let mut s = status.clone();
            s["sha"] = json!(sha);
            statuses.push((id, s));
        }
    }
    let mut outcome = "success";
    for (context, app) in required {
        let pinned = !matches!(app, None | Some(-1));
        let mut selected = vec![];
        for &run in &runs {
            if run["name"].as_str() != Some(context.as_str()) {
                continue;
            }
            if !pinned || pin(&run["app"]["id"])? == app {
                selected.push(run);
            }
        }
        let latest = statuses
            .iter()
            .filter(|(_, s)| s["context"].as_str() == Some(context.as_str()))
            .max_by_key(|(id, _)| *id)
            .map(|(_, s)| s);
        if !pinned {
            selected.extend(latest);
        }
        if selected.is_empty() {
            let (kind, item) = if let Some(s) = latest {
                r["detail"] = json!("A commit status cannot verify the configured GitHub App ID.");
                r["recovery"]=json!("Obtain authoritative GitHub App attribution before retrying completion. Do not remove the source pin or force completion. Use kanban_block to retain the task and workspace.");
                (
                    "unverifiable_app",
                    json!({"name":context,"id":s["id"],"url":s["target_url"],"head_sha":sha,
                    "classification":"unverifiable_app","conclusion":s["state"],"required_app_id":app}),
                )
            } else {
                (
                    "missing",
                    json!({"name":context,"classification":"missing","head_sha":sha}),
                )
            };
            if outcome == "success" {
                outcome = kind;
            }
            r["checks"].as_array_mut().unwrap().push(item);
        }
        for check in selected {
            let is_run = check.get("conclusion").is_some();
            let conclusion = if is_run {
                &check["conclusion"]
            } else {
                &check["state"]
            };
            let kind = classify(check, sha, conclusion.as_str(), is_run);
            if outcome == "success" {
                outcome = kind;
            }
            let url = check["html_url"]
                .as_str()
                .filter(|s| !s.is_empty())
                .or_else(|| check["target_url"].as_str());
            r["checks"].as_array_mut().unwrap().push(json!({"name":context,"id":check["id"],"url":url,
                "head_sha":check.get("head_sha").unwrap_or(&check["sha"]),"classification":kind,"conclusion":conclusion}));
        }
    }
    let current = api(&format!("repos/{repo}/pulls/{num}"), None, false)?;
    if string(&current["head"]["sha"])? != sha
        || string(&current["base"]["ref"])? != branch
        || (string(&current["state"])? == "closed" && current["merged"] != true)
    {
        r["classification"] = json!("stale");
        r["detail"] = json!("PR head/base changed while collecting evidence; retry.");
    } else {
        r["classification"] = json!(outcome);
        r["ok"] = json!(outcome == "success");
    }
    Ok(())
}
pub const ORDERED_GH_GITHUB_LOGIN_KEYS: &[&str] = &["GH_TOKEN", "GITHUB_TOKEN", "GH_CONFIG_DIR"];

pub const ORDERED_GH_TRANSPORT_KEYS: &[&str] = &[
    "HTTPS_PROXY",
    "HTTP_PROXY",
    "ALL_PROXY",
    "NO_PROXY",
    "https_proxy",
    "http_proxy",
    "all_proxy",
    "no_proxy",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
];

pub const ORDERED_GH_LOGIN_KEYS: &[&str] = &[
    "GH_TOKEN",
    "GITHUB_TOKEN",
    "GH_ENTERPRISE_TOKEN",
    "GITHUB_ENTERPRISE_TOKEN",
    "GH_HOST",
    "GH_CONFIG_DIR",
];

crate::native::patterns::compiled!(REPO_PATTERN, r#"\A(?:[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+)\z"#);

crate::native::patterns::compiled!(
    PR_PATTERN,
    r#"\A(?:https://github\.com/([A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+)/pull/([1-9][0-9]*))\z"#
);

crate::native::inputs::fields! {
    @module result_inputs;
    Status {
        target_url,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Current {
        merged,
    }
    Value {
        errors,
    }
}

crate::native::inputs::required! {
    Check {
        id,
        state,
    }
    Current {
        base,
        head,
        state,
    }
    Page {
        check_runs,
    }
    Pr {
        base_ref_name ["baseRefName"],
        head_ref_oid ["headRefOid"],
        state,
    }
    Receipt {
        checks,
        classification,
    }
    Repository {
        pull_request ["pullRequest"],
    }
    Rule {
        parameters,
        type_field ["type"],
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Check {
        conclusion ["conclusion"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Check {
        html_url_or_target_url ["html_url", "target_url"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Check {
        conclusion,
        sha,
        status,
    }
    Pr {
        base_ref ["baseRef"] || {},
    }
    Protection {
        required_status_checks ["requiredStatusChecks"] => [],
    }
}

crate::native::inputs::assign! {
    Receipt {
        set_classification ["classification"],
        set_detail ["detail"],
        set_head_sha ["head_sha"],
        set_ok ["ok"],
        set_pr_url ["pr_url"],
        set_recovery ["recovery"],
        set_required ["required"],
    }
}

crate::native::inputs::checks! {
    Check {
        status_is_not_completed ["status"] ne => "completed",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_pr() {
        assert!(validate_contract(Some("owner/repo")).is_ok());
        assert!(parse_pr("https://github.com/a/b/pull/01").is_none());
        assert!(parse_pr("https://github.com/a/b/pull/1?x").is_none());
        assert_eq!(
            classify(
                &json!({"head_sha":"abc","status":"completed"}),
                "def",
                Some("success"),
                true
            ),
            "stale"
        );
        assert_eq!(
            classify(
                &json!({"head_sha":"abc","status":"in_progress"}),
                "abc",
                Some("success"),
                true
            ),
            "pending"
        );
    }
}
