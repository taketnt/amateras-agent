use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new("GET", "/api/git/status", "git_status_route")
        .router("git")
        .params(&[Param::new("path", Kind::Str, true)]),
    Route::new("GET", "/api/git/gh-auth", "gh_auth_status_route")
        .router("git")
        .params(&[Param::new("refresh", Kind::Bool, false).fallback("false")]),
    Route::new("GET", "/api/git/github-pr", "github_pr_preview_route")
        .router("git")
        .params(&[
            Param::new("owner", Kind::Str, false).fallback(""),
            Param::new("repo", Kind::Str, false).fallback(""),
            Param::new("number", Kind::Str, false).fallback(""),
            Param::new("profile", Kind::Str, false),
        ]),
    Route::new("GET", "/api/git/worktrees", "git_worktrees_route")
        .router("git")
        .params(&[Param::new("path", Kind::Str, true)]),
    Route::new("GET", "/api/git/branches", "git_branches_route")
        .router("git")
        .params(&[Param::new("path", Kind::Str, true)]),
    Route::new("GET", "/api/git/base-branches", "git_base_branches_route")
        .router("git")
        .params(&[Param::new("path", Kind::Str, true)]),
    Route::new("GET", "/api/git/review/list", "git_review_list_route")
        .router("git")
        .params(&[
            Param::new("path", Kind::Str, true),
            Param::new("scope", Kind::Str, false).fallback("uncommitted"),
            Param::new("base", Kind::Str, false),
        ]),
    Route::new("GET", "/api/git/review/diff", "git_review_diff_route")
        .router("git")
        .params(&[
            Param::new("path", Kind::Str, true),
            Param::new("file", Kind::Str, true),
            Param::new("scope", Kind::Str, false).fallback("uncommitted"),
            Param::new("base", Kind::Str, false),
            Param::new("staged", Kind::Bool, false).fallback("false"),
        ]),
    Route::new("GET", "/api/git/file-diff", "git_file_diff_route")
        .router("git")
        .params(&[
            Param::new("path", Kind::Str, true),
            Param::new("file", Kind::Str, true),
        ]),
    Route::new(
        "GET",
        "/api/git/review/commit-context",
        "git_commit_context_route",
    )
    .router("git")
    .params(&[Param::new("path", Kind::Str, true)]),
    Route::new("GET", "/api/git/review/rev-parse", "git_rev_parse_route")
        .router("git")
        .params(&[
            Param::new("path", Kind::Str, true),
            Param::new("ref", Kind::Str, false),
        ]),
    Route::new("GET", "/api/git/review/ship-info", "git_ship_info_route")
        .router("git")
        .params(&[Param::new("path", Kind::Str, true)]),
    Route::new("POST", "/api/git/review/pr-list", "git_pr_list_route")
        .router("git")
        .body("GitPrListBody", true),
    Route::new("POST", "/api/git/review/stage", "git_stage_route")
        .router("git")
        .body("GitFileBody", true),
    Route::new("POST", "/api/git/review/unstage", "git_unstage_route")
        .router("git")
        .body("GitFileBody", true),
    Route::new("POST", "/api/git/review/revert", "git_revert_route")
        .router("git")
        .body("GitFileBody", true),
    Route::new("POST", "/api/git/review/commit", "git_commit_route")
        .router("git")
        .body("GitCommitBody", true),
    Route::new("POST", "/api/git/review/push", "git_push_route")
        .router("git")
        .body("GitPathBody", true),
    Route::new("POST", "/api/git/review/create-pr", "git_create_pr_route")
        .router("git")
        .body("GitPathBody", true),
    Route::new("POST", "/api/git/worktree/add", "git_worktree_add_route")
        .router("git")
        .body("GitWorktreeAddBody", true),
    Route::new(
        "POST",
        "/api/git/worktree/remove",
        "git_worktree_remove_route",
    )
    .router("git")
    .body("GitWorktreeRemoveBody", true),
    Route::new("POST", "/api/git/branch/switch", "git_branch_switch_route")
        .router("git")
        .body("GitBranchSwitchBody", true),
];

pub const GITHUB_PR_MAX_CONCURRENT: usize = 4;

use crate::hermes_cli::{
    web_deps::{Host, Invocation},
    web_git::{Changes, Inventory},
    web_routers::chat_workspaces::{permits, workspace_path},
};
use serde_json::{json, Value};
use std::path::Path;

/// The host grants read access to the whole repository's metadata,
/// including paths of its linked worktrees. Rebuild when that grant or
/// the current checkout changes.
pub struct GitDashboard<'a> {
    pub profile: &'a str,
    pub home: &'a Path,
    pub root: &'a Path,
    pub inventory: &'a Inventory,
    pub changes: Option<&'a Changes>,
}
impl Host for GitDashboard<'_> {
    fn authorize(&self, call: &Invocation<'_>) -> bool {
        permits(call, self.profile)
            && self.root.is_absolute()
            && self.root.parent().is_some()
            && matches!(
                call.request.route.operation,
                "git_worktrees_route"
                    | "git_branches_route"
                    | "git_base_branches_route"
                    | "git_status_route"
                    | "git_review_list_route"
            )
    }
    fn invoke(&self, call: Invocation<'_>) -> Result<Value, u16> {
        if !self.authorize(&call) {
            return Err(403);
        }
        let args = call.arguments()?;
        let path = workspace_path(args["path"].as_str().ok_or(422u16)?, self.home)?;
        if path != self.root {
            return Err(403);
        }
        match call.request.route.operation {
            "git_worktrees_route" => Ok(json!({"worktrees":self.inventory.worktrees})),
            "git_branches_route" => Ok(json!({"branches":self.inventory.branches})),
            "git_base_branches_route" => Ok(json!({"branches":self.inventory.bases})),
            "git_status_route" => Ok(self.changes.map_or(Value::Null, |v| v.status.clone())),
            "git_review_list_route" => {
                if args["scope"] != "uncommitted" {
                    return Err(400);
                }
                Ok(self
                    .changes
                    .map_or_else(|| json!({"files":[],"base":null}), |v| v.review.clone()))
            }
            _ => Err(403),
        }
    }
}
