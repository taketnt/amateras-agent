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

use crate::hermes_cli::{
    web_git::{Review, Side},
    web_routers::files::blocked,
};
use std::path::Component;

/// Only attach a review to the repository whose already authorized
/// patches it contains. No path received over HTTP is opened here.
pub struct GitReview<'a> {
    pub dashboard: GitDashboard<'a>,
    pub review: &'a Review,
}
fn readable(name: &str) -> bool {
    let path = Path::new(name);
    !name.is_empty()
        && name.len() <= 4096
        && !name.ends_with('/')
        && !name.contains("//")
        && !name.split('/').any(|part| part == ".")
        && path.components().all(|c| matches!(c, Component::Normal(_)))
        && !blocked(path)
}
impl GitReview<'_> {
    fn file<'a>(&self, file: &'a str) -> Result<&'a str, u16> {
        let path = Path::new(file);
        let relative = if path.is_absolute() {
            path.strip_prefix(self.dashboard.root)
                .ok()
                .and_then(Path::to_str)
                .ok_or(403u16)?
        } else {
            file
        };
        if !readable(relative) {
            return Err(403);
        }
        Ok(relative)
    }
}
impl Host for GitReview<'_> {
    fn authorize(&self, call: &Invocation<'_>) -> bool {
        self.dashboard.authorize(call)
            || (permits(call, self.dashboard.profile)
                && self.dashboard.root.is_absolute()
                && self.dashboard.root.parent().is_some()
                && matches!(
                    call.request.route.operation,
                    "git_review_diff_route"
                        | "git_file_diff_route"
                        | "git_rev_parse_route"
                        | "git_commit_context_route"
                ))
    }
    fn invoke(&self, call: Invocation<'_>) -> Result<Value, u16> {
        if !self.authorize(&call) {
            return Err(403);
        }
        let op = call.request.route.operation;
        if op != "git_review_list_route" && self.dashboard.authorize(&call) {
            return self.dashboard.invoke(call);
        }
        let args = call.arguments()?;
        let string = |key: &str| args[key].as_str().unwrap_or_default();
        if workspace_path(string("path"), self.dashboard.home)? != self.dashboard.root {
            return Err(403);
        }
        let scope = string("scope");
        let base = string("base");
        match op {
            "git_review_list_route" => {
                self.review
                    .list(scope, base, self.dashboard.changes, readable)
            }
            "git_review_diff_route" | "git_file_diff_route" => {
                let path = self.file(string("file"))?;
                let diff = if op == "git_file_diff_route" {
                    self.review.diff(Side::Head, path)
                } else if scope == "uncommitted" {
                    self.review.diff(
                        if args["staged"] == true {
                            Side::Index
                        } else {
                            Side::Working
                        },
                        path,
                    )
                } else {
                    self.review.comparison_diff(scope, base, path)?
                };
                Ok(json!({"diff":diff}))
            }
            "git_rev_parse_route" => Ok(json!({"sha":self.review.revision(string("ref"))?})),
            "git_commit_context_route" => Ok(self.review.context(self.dashboard.changes, readable)),
            _ => Err(403),
        }
    }
}

use crate::hermes_cli::github_pr_preview::{Previews, Reference};
impl Host for Previews<'_> {
    fn authorize(&self, call: &Invocation<'_>) -> bool {
        permits(call, self.profile()) && call.request.route.operation == "github_pr_preview_route"
    }
    fn invoke(&self, call: Invocation<'_>) -> Result<Value, u16> {
        if !self.authorize(&call) {
            return Err(403);
        }
        let args = call.arguments()?;
        let val = |k: &str| args[k].as_str().unwrap_or_default();
        let reference = Reference::new(val("owner"), val("repo"), val("number"))?;
        self.get(&reference)
    }
}

use crate::hermes_cli::{
    dashboard_auth::base::Source,
    web_git::{LoginCache, PullReader, Repository},
    web_models,
};

/// One login cache per authorized profile and repository binding.
pub struct GithubDashboard<'a> {
    profile: &'a str,
    home: &'a Path,
    root: &'a Path,
    repository: &'a Repository,
    reader: &'a dyn PullReader,
    login: LoginCache,
}
impl<'a> GithubDashboard<'a> {
    pub fn new(
        profile: &'a str,
        home: &'a Path,
        root: &'a Path,
        repository: &'a Repository,
        reader: &'a dyn PullReader,
    ) -> Result<Self, u16> {
        if !root.is_absolute()
            || root.parent().is_none()
            || !home.is_absolute()
            || profile.trim() != profile
            || profile.is_empty()
            || profile == "all"
            || profile.chars().any(char::is_control)
            || root.components().any(|part| part == Component::ParentDir)
        {
            return Err(400);
        }
        Ok(Self {
            profile,
            home,
            root,
            repository,
            reader,
            login: LoginCache::default(),
        })
    }
    fn check_root(&self, path: &Value) -> Result<(), u16> {
        let path = workspace_path(path.as_str().ok_or(422u16)?, self.home)?;
        if path != self.root {
            return Err(403);
        }
        Ok(())
    }
    fn list(&self, body: &Value) -> Result<Value, u16> {
        web_models::validate("GitPrListBody", body).map_err(|_| 422u16)?;
        self.check_root(&body["path"])?;
        let branches: Vec<_> = body["branches"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        let numbers: Vec<_> = body["numbers"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_u64)
            .collect();
        Ok(self.repository.pulls(self.reader, &branches, &numbers))
    }
}
impl Host for GithubDashboard<'_> {
    fn authorize(&self, call: &Invocation<'_>) -> bool {
        let route = call.request.route;
        match (route.method, route.operation) {
            ("GET", "gh_auth_status_route" | "git_ship_info_route") => permits(call, self.profile),
            ("POST", "git_pr_list_route") => {
                call.principal.is_some_and(|p| {
                    p.valid()
                        && matches!(p.source, Source::Native | Source::Bearer | Source::Session)
                        && p.profile.as_deref().is_none_or(|s| s == self.profile)
                }) && call
                    .request
                    .query
                    .get("profile")
                    .is_none_or(|s| s == self.profile)
                    && call
                        .json
                        .and_then(|v| v.get("profile"))
                        .is_none_or(|v| v == self.profile)
            }
            _ => false,
        }
    }
    fn invoke(&self, call: Invocation<'_>) -> Result<Value, u16> {
        if !self.authorize(&call) {
            return Err(403);
        }
        let args = call.arguments()?;
        match call.request.route.operation {
            "gh_auth_status_route" => {
                let login = self.login.get(self.reader, args["refresh"] == true);
                Ok(json!({"available":login.available,"authenticated":login.authenticated}))
            }
            "git_ship_info_route" => {
                self.check_root(&args["path"])?;
                Ok(self.repository.ship_info(self.reader))
            }
            "git_pr_list_route" => self.list(call.json.ok_or(422u16)?),
            _ => Err(403),
        }
    }
}

/// Combine the read-only Git operations without widening any individual
/// route's authority. Components must refer to the same workspace.
pub struct GitWorkspace<'a> {
    review: &'a GitReview<'a>,
    github: &'a GithubDashboard<'a>,
    previews: &'a Previews<'a>,
}
impl<'a> GitWorkspace<'a> {
    pub fn new(
        review: &'a GitReview<'a>,
        github: &'a GithubDashboard<'a>,
        previews: &'a Previews<'a>,
    ) -> Result<Self, u16> {
        let local = &review.dashboard;
        if local.profile != github.profile
            || local.profile != previews.profile()
            || local.home != github.home
            || local.root != github.root
        {
            return Err(403);
        }
        Ok(Self {
            review,
            github,
            previews,
        })
    }
    fn handler(&self, operation: &str) -> &dyn Host {
        match operation {
            "github_pr_preview_route" => self.previews,
            "gh_auth_status_route" | "git_ship_info_route" | "git_pr_list_route" => self.github,
            _ => self.review,
        }
    }
}
impl Host for GitWorkspace<'_> {
    fn authorize(&self, call: &Invocation<'_>) -> bool {
        self.handler(call.request.route.operation).authorize(call)
    }
    fn invoke(&self, call: Invocation<'_>) -> Result<Value, u16> {
        self.handler(call.request.route.operation).invoke(call)
    }
}
