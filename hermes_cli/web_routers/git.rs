use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] =
    &[
        Route::new("GET", "/api/git/status", "git_status_route").params(&[Param::new(
            "path",
            Kind::Str,
            true,
        )]),
        Route::new("GET", "/api/git/gh-auth", "gh_auth_status_route").params(&[Param::new(
            "refresh",
            Kind::Bool,
            false,
        )]),
        Route::new("GET", "/api/git/github-pr", "github_pr_preview_route").params(&[
            Param::new("owner", Kind::Str, false),
            Param::new("repo", Kind::Str, false),
            Param::new("number", Kind::Str, false),
            Param::new("profile", Kind::Str, false),
        ]),
        Route::new("GET", "/api/git/worktrees", "git_worktrees_route").params(&[Param::new(
            "path",
            Kind::Str,
            true,
        )]),
        Route::new("GET", "/api/git/branches", "git_branches_route").params(&[Param::new(
            "path",
            Kind::Str,
            true,
        )]),
        Route::new("GET", "/api/git/base-branches", "git_base_branches_route")
            .params(&[Param::new("path", Kind::Str, true)]),
        Route::new("GET", "/api/git/review/list", "git_review_list_route").params(&[
            Param::new("path", Kind::Str, true),
            Param::new("scope", Kind::Str, false),
            Param::new("base", Kind::Str, false),
        ]),
        Route::new("GET", "/api/git/review/diff", "git_review_diff_route").params(&[
            Param::new("path", Kind::Str, true),
            Param::new("file", Kind::Str, true),
            Param::new("scope", Kind::Str, false),
            Param::new("base", Kind::Str, false),
            Param::new("staged", Kind::Bool, false),
        ]),
        Route::new("GET", "/api/git/file-diff", "git_file_diff_route").params(&[
            Param::new("path", Kind::Str, true),
            Param::new("file", Kind::Str, true),
        ]),
        Route::new(
            "GET",
            "/api/git/review/commit-context",
            "git_commit_context_route",
        )
        .params(&[Param::new("path", Kind::Str, true)]),
        Route::new("GET", "/api/git/review/rev-parse", "git_rev_parse_route").params(&[
            Param::new("path", Kind::Str, true),
            Param::new("ref", Kind::Str, false),
        ]),
        Route::new("GET", "/api/git/review/ship-info", "git_ship_info_route")
            .params(&[Param::new("path", Kind::Str, true)]),
        Route::new("POST", "/api/git/review/pr-list", "git_pr_list_route")
            .body("GitPrListBody", true),
        Route::new("POST", "/api/git/review/stage", "git_stage_route").body("GitFileBody", true),
        Route::new("POST", "/api/git/review/unstage", "git_unstage_route")
            .body("GitFileBody", true),
        Route::new("POST", "/api/git/review/revert", "git_revert_route").body("GitFileBody", true),
        Route::new("POST", "/api/git/review/commit", "git_commit_route")
            .body("GitCommitBody", true),
        Route::new("POST", "/api/git/review/push", "git_push_route").body("GitPathBody", true),
        Route::new("POST", "/api/git/review/create-pr", "git_create_pr_route")
            .body("GitPathBody", true),
        Route::new("POST", "/api/git/worktree/add", "git_worktree_add_route")
            .body("GitWorktreeAddBody", true),
        Route::new(
            "POST",
            "/api/git/worktree/remove",
            "git_worktree_remove_route",
        )
        .body("GitWorktreeRemoveBody", true),
        Route::new("POST", "/api/git/branch/switch", "git_branch_switch_route")
            .body("GitBranchSwitchBody", true),
    ];
