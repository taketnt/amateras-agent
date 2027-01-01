//! Approved takeover of an already staged native installation.
use super::{
    _launchers::{installation_command, Launch},
    update_cmd_git::is_object_id,
    update_handoff,
};
use serde_json::Value;
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Completion {
    pub code: i32,
    pub receipt_handled: bool,
    pub resume_handled: bool,
    pub finish_owed: bool,
}

pub fn head_sha(head: &str, loose: Option<&str>, packed: &str) -> Option<String> {
    let head = head.trim_start_matches('\u{feff}').trim();
    let candidate = if let Some(reference) = head.strip_prefix("ref:") {
        let reference = reference.trim();
        if !reference.starts_with("refs/")
            || reference.contains("..")
            || reference.chars().any(char::is_whitespace)
        {
            return None;
        }
        match loose {
            Some(value) => value.trim(),
            None => packed
                .lines()
                .filter_map(|line| line.split_once(' '))
                .find_map(|(id, name)| (name == reference).then_some(id))?,
        }
    } else {
        head
    };
    (is_object_id(candidate) && !candidate.bytes().any(|b| b.is_ascii_uppercase()))
        .then(|| candidate.into())
}

pub struct Prepared {
    pub root: PathBuf,
    pub command: Launch,
    pub update_id: String,
    pub sha: String,
}

pub fn prepare(root: &Path, request: &Value, sha: &str) -> Result<Prepared, String> {
    let selected = root
        .canonicalize()
        .map_err(|_| "installation unavailable")?;
    let claimed = Path::new(
        request["root"]
            .as_str()
            .ok_or("missing installation root")?,
    );
    if !claimed.is_absolute() || claimed.canonicalize().ok().as_ref() != Some(&selected) {
        return Err("foreign installation".into());
    }
    let update_id = request["update_id"]
        .as_str()
        .filter(|s| {
            !s.is_empty()
                && s.len() <= 128
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
        })
        .ok_or("invalid update identity")?;
    let sha = head_sha(sha, None, "").ok_or("invalid checkout identity")?;
    let command = installation_command(
        &selected,
        &[OsString::from("update")],
        request["home"].as_str().map(Path::new),
    )?;
    Ok(Prepared {
        root: selected,
        command,
        update_id: update_id.to_owned(),
        sha,
    })
}

/// The host authorizes the exact installation and update, retains the lock and
/// rechecks the staged artifact before committing. No external acquisition.
pub trait TakeoverHost {
    fn authorize(&self, plan: &Prepared, request: &Value) -> bool;
    fn lock(&mut self, root: &Path) -> Result<(), String>;
    fn unlock(&mut self, root: &Path);
    fn arm_restart(&mut self, plan: &Prepared) -> Result<(), String>;
    fn commit_staged(&mut self, plan: &Prepared) -> Result<(), String>;
    fn finish(&mut self, plan: &Prepared, request: &Value) -> Result<Completion, String>;
    fn record(&mut self, plan: &Prepared, result: Completion) -> bool;
}

pub fn takeover(
    root: &Path,
    payload: &Value,
    args: &[OsString],
    sha: &str,
    host: &mut impl TakeoverHost,
) -> Result<Completion, String> {
    let request =
        update_handoff::takeover_request(payload, args).map_err(|_| "invalid update handoff")?;
    if request.get("stopped_serves").is_some() {
        return Err("separate serve recovery required".into());
    }
    let plan = prepare(root, &request, sha)?;
    if !host.authorize(&plan, &request) {
        return Err("takeover denied".into());
    }
    host.lock(&plan.root)?;
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let transition = host
            .arm_restart(&plan)
            .and_then(|_| host.commit_staged(&plan));
        let mut result = if transition.is_err() {
            Completion {
                code: 1,
                ..Completion::default()
            }
        } else {
            // Once installed, unacknowledged completion is owed, not a second commit.
            plan.command
                .revalidate()
                .map_err(String::from)
                .and_then(|_| host.finish(&plan, &request))
                .unwrap_or(Completion {
                    finish_owed: true,
                    ..Completion::default()
                })
        };
        if !result.receipt_handled {
            result.receipt_handled = host.record(&plan, result);
        }
        result
    }));
    host.unlock(&plan.root);
    match outcome {
        Ok(result) => Ok(result),
        Err(panic) => std::panic::resume_unwind(panic),
    }
}

crate::native::patterns::compiled!(SHA_PATTERN, r#"\A(?:[0-9a-f]{40}|[0-9a-f]{64})\z"#);

crate::native::inputs::fields! {
    Request {
        gateway_mode,
        receipt || {},
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    OldReceipt {
        update_id,
    }
}

crate::native::inputs::required! {
    Request {
        root,
        update_id,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Request {
        stopped_serves ["stopped_serves"],
    }
}

crate::native::inputs::assign! {
    Request {
        set_pm_receipt ["pm_receipt"],
        set_receipt ["receipt"],
        set_update_id ["update_id"],
    }
}

crate::native::inputs::checks! {
    Request {
        has_gateway_mode ["gateway_mode"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn require_exact_packed_reference() {
        let sha = "a".repeat(40);
        let packed = format!(
            "{} refs/heads/not-main\n{sha} refs/heads/main\n",
            "b".repeat(40)
        );
        assert_eq!(head_sha("ref: refs/heads/main", None, &packed), Some(sha));
        assert!(head_sha("ref: refs/../escape", Some(&"c".repeat(40)), "").is_none());
        assert!(head_sha("1234", None, "").is_none());
    }
}
