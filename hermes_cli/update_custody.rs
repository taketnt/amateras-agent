//! Classify an updater-owned Git command before a host launches it.
//! Classification is not permission to run a command or proof of lock ownership.
use super::update_receipt::UpdateReceipt;
use std::collections::BTreeMap;

pub fn git_subcommand<'a>(args: &'a [&str]) -> Option<&'a str> {
    let mut iter = args.iter().copied();
    while let Some(arg) = iter.next() {
        match arg {
            "-c" | "-C" | "--git-dir" | "--work-tree" | "--namespace" | "--exec-path"
            | "--config-env" | "--super-prefix" | "--attr-source" | "--list-cmds" => {
                iter.next()?;
            }
            _ if arg.starts_with('-') => {}
            _ => return Some(arg),
        }
    }
    None
}

pub fn is_local_mutator(args: &[&str]) -> bool {
    matches!(
        git_subcommand(args),
        Some(
            "add"
                | "am"
                | "apply"
                | "checkout"
                | "checkout-index"
                | "cherry-pick"
                | "clean"
                | "commit"
                | "gc"
                | "merge"
                | "mv"
                | "pack-objects"
                | "read-tree"
                | "rebase"
                | "reset"
                | "restore"
                | "revert"
                | "rm"
                | "stash"
                | "switch"
                | "update-index"
                | "update-ref"
                | "symbolic-ref"
                | "tag"
                | "branch"
                | "worktree"
        )
    )
}

pub fn remove_git_location_env(allowed: &mut BTreeMap<String, String>) {
    allowed.retain(|name, _| {
        !matches!(
            name.to_ascii_uppercase().as_str(),
            "GIT_DIR"
                | "GIT_WORK_TREE"
                | "GIT_COMMON_DIR"
                | "GIT_INDEX_FILE"
                | "GIT_OBJECT_DIRECTORY"
                | "GIT_ALTERNATE_OBJECT_DIRECTORIES"
                | "GIT_NAMESPACE"
        )
    });
}

#[derive(Debug, PartialEq, Eq)]
pub struct ChildPlan {
    pub arguments: Vec<String>,
    pub inherit_checkout_lock: bool,
    pub needs_prefetch_check: bool,
}

/// The caller supplies pre-authorized Git arguments, never shell text.
pub fn plan_git(
    args: &[&str],
    owner_watch: bool,
    can_inherit_lock: bool,
    receipt: &mut UpdateReceipt,
    at: &str,
) -> Result<ChildPlan, &'static str> {
    let local = is_local_mutator(args);
    let subcommand = git_subcommand(args);
    if subcommand.is_none() || !owner_watch || (local && !can_inherit_lock) {
        receipt.step("update_custody", false, "Child supervision unavailable", at);
        return Err("cannot supervise update child");
    }
    let mut arguments = vec!["-c", "gc.autoDetach=false", "-c", "maintenance.auto=false"];
    if local {
        arguments.extend(["-c", "core.fsmonitor=false", "-c", "credential.helper="]);
    }
    arguments.extend_from_slice(args);
    Ok(ChildPlan {
        arguments: arguments.into_iter().map(str::to_owned).collect(),
        inherit_checkout_lock: local,
        needs_prefetch_check: matches!(
            subcommand,
            Some("checkout" | "merge" | "read-tree" | "reset" | "switch")
        ),
    })
}

crate::native::inputs::fields! {
    Kwargs {
        creationflags => 0,
        cwd,
    }
}

pub const DRAIN_SECONDS: usize = 5;

crate::native::inputs::required! {
    Kwargs {
        env,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Kwargs {
        preexec_fn ["preexec_fn"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Kwargs {
        env,
    }
    Stage {
        name,
    }
}

crate::native::inputs::edits! {
    Kwargs {
        pop_capture_output remove ["capture_output"] => false,
        pop_check remove ["check"] => false,
        pop_input remove ["input"] => null,
        pop_timeout remove ["timeout"] => null,
    }
}

crate::native::inputs::assign! {
    Kwargs {
        set_creationflags ["creationflags"],
        set_env ["env"],
        set_pass_fds ["pass_fds"],
        set_preexec_fn ["preexec_fn"],
        set_stdin ["stdin"],
        set_stdout ["stdout"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn lookup_skips_global_values_and_never_leaks_command_text() {
        let mut run = UpdateReceipt::begin("one", "now", json!({})).unwrap();
        let args = ["-C", "private", "-c", "a=b", "switch", "branch"];
        assert_eq!(git_subcommand(&args), Some("switch"));
        assert!(plan_git(&args, true, false, &mut run, "now").is_err());
        assert!(!run.data().to_string().contains("private"));
        assert!(
            plan_git(&args, true, true, &mut run, "now")
                .unwrap()
                .needs_prefetch_check
        );
        assert!(
            !plan_git(&["status"], true, false, &mut run, "now")
                .unwrap()
                .inherit_checkout_lock
        );
    }

    #[test]
    fn locations_cannot_redirect_checkout() {
        let mut env = BTreeMap::from([
            ("GIT_WORK_TREE".into(), "other".into()),
            ("PATH".into(), "bin".into()),
        ]);
        remove_git_location_env(&mut env);
        assert_eq!(env.len(), 1);
        assert_eq!(env["PATH"], "bin");
    }
}
