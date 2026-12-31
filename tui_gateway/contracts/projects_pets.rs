pub mod wire {
    use crate::contracts::base::{optional, required, wire_type, Shape::*};
    wire_type!(
        OptionalProjectResult,
        Object(
            &[optional(
                "project",
                &Union(&[Named(&ProjectInfo::MODEL), Null])
            )],
            false
        )
    );
    wire_type!(
        ProjectIdParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("id", &Text)
            ],
            false
        )
    );
    wire_type!(
        ProjectResult,
        Object(&[required("project", &Named(&ProjectInfo::MODEL))], false)
    );
    wire_type!(
        ProjectsAddFolderParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("id", &Text),
                required("path", &Text),
                optional("label", &Union(&[Text, Null])),
                optional("is_primary", &Boolean)
            ],
            false
        )
    );
    wire_type!(
        ProjectsArchiveParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("id", &Text),
                optional("restore", &Boolean)
            ],
            false
        )
    );
    wire_type!(
        ProjectsCreateParams,
        Object(
            &[
                optional("description", &Union(&[Text, Null])),
                optional("profile", &Union(&[Text, Null])),
                required("name", &Text),
                optional("folders", &Union(&[List(&Text, usize::MAX), Null])),
                optional("slug", &Union(&[Text, Null])),
                optional("primary_path", &Union(&[Text, Null])),
                optional("icon", &Union(&[Text, Null])),
                optional("color", &Union(&[Text, Null])),
                optional("board_slug", &Union(&[Text, Null])),
                optional("use", &Boolean),
                optional("agents", &Union(&[List(&Text, usize::MAX), Null]))
            ],
            false
        )
    );
    wire_type!(
        ProjectsDiscoverReposParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                optional("scan", &Boolean)
            ],
            false
        )
    );
    wire_type!(
        ProjectsDiscoverReposResult,
        Object(
            &[
                required("repos", &List(&Named(&DiscoveredRepo::MODEL), usize::MAX)),
                optional(
                    "discovery_policy",
                    &Union(&[Named(&RepoDiscoveryPolicy::MODEL), Null])
                )
            ],
            false
        )
    );
    wire_type!(
        ProjectsForCwdParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                optional("cwd", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        ProjectsForCwdResult,
        Object(
            &[
                optional("project", &Union(&[Named(&ProjectInfo::MODEL), Null])),
                required("cwd", &Text),
                optional("branch", &Text)
            ],
            false
        )
    );
    wire_type!(
        ProjectsPayload,
        Object(
            &[
                required("projects", &List(&Named(&ProjectInfo::MODEL), usize::MAX)),
                optional("active_id", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        ProjectsProjectSessionsParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("project_id", &Text),
                optional("session_limit", &Union(&[Integer, Null])),
                optional("limit", &Union(&[Integer, Null])),
                optional("cursor", &Union(&[Text, Null])),
                optional("pinned_ids", &Union(&[List(&Text, usize::MAX), Null]))
            ],
            false
        )
    );
    wire_type!(
        ProjectsProjectSessionsResult,
        Object(
            &[optional(
                "project",
                &Union(&[Named(&ProjectTreeNode::MODEL), Null])
            )],
            false
        )
    );
    wire_type!(
        ProjectsRecordReposParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                optional(
                    "repos",
                    &Union(&[
                        List(&Union(&[Named(&RecordRepoItem::MODEL), Text]), usize::MAX),
                        Null
                    ])
                ),
                optional(
                    "discovery_policy",
                    &Union(&[Named(&RepoDiscoveryPolicyParams::MODEL), Null])
                )
            ],
            false
        )
    );
    wire_type!(
        ActiveIdResult,
        Object(&[optional("active_id", &Union(&[Text, Null]))], false)
    );
    wire_type!(
        ProjectFolderParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("id", &Text),
                required("path", &Text)
            ],
            false
        )
    );
    wire_type!(
        ProjectsRecordReposResult,
        Object(
            &[
                required("repos", &List(&Named(&DiscoveredRepo::MODEL), usize::MAX)),
                optional(
                    "discovery_policy",
                    &Union(&[Named(&RepoDiscoveryPolicy::MODEL), Null])
                ),
                required("accepted", &Boolean)
            ],
            false
        )
    );
    wire_type!(
        ProjectsSetActiveParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                optional("id", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        ProjectsSetAgentsParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("id", &Text),
                required("agents", &List(&Text, usize::MAX))
            ],
            false
        )
    );
    wire_type!(
        ProjectsTreeParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                optional("preview_limit", &Union(&[Integer, Null])),
                optional("session_limit", &Union(&[Integer, Null])),
                optional("per_project_limit", &Union(&[Integer, Null])),
                optional("pinned_ids", &Union(&[List(&Text, usize::MAX), Null]))
            ],
            false
        )
    );
    wire_type!(
        ProjectsTreeResult,
        Object(
            &[
                required(
                    "projects",
                    &List(&Named(&ProjectTreeNode::MODEL), usize::MAX)
                ),
                optional("active_id", &Union(&[Text, Null])),
                optional("scoped_session_ids", &List(&Text, usize::MAX))
            ],
            false
        )
    );
    wire_type!(
        ProjectsUpdateParams,
        Object(
            &[
                optional("description", &Union(&[Text, Null])),
                optional("profile", &Union(&[Text, Null])),
                required("id", &Text),
                optional("name", &Union(&[Text, Null])),
                optional("icon", &Union(&[Text, Null])),
                optional("color", &Union(&[Text, Null])),
                optional("board_slug", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        DiscoveredRepo,
        Object(
            &[
                required("root", &Text),
                optional("label", &Text),
                optional("sessions", &Integer),
                optional("last_active", &Number)
            ],
            false
        )
    );
    wire_type!(
        ProjectInfo,
        Object(
            &[
                optional("description", &Union(&[Text, Null])),
                required("id", &Text),
                required("slug", &Text),
                required("name", &Text),
                optional("icon", &Union(&[Text, Null])),
                optional("color", &Union(&[Text, Null])),
                optional("board_slug", &Union(&[Text, Null])),
                optional("primary_path", &Union(&[Text, Null])),
                optional("archived", &Boolean),
                required("created_at", &Integer),
                optional("folders", &List(&Named(&ProjectFolder::MODEL), usize::MAX)),
                optional("agents", &Union(&[List(&Text, usize::MAX), Null]))
            ],
            false
        )
    );
    wire_type!(
        ProjectTreeNode,
        Object(
            &[
                required("id", &Text),
                required("label", &Text),
                optional("path", &Union(&[Text, Null])),
                optional("color", &Union(&[Text, Null])),
                optional("icon", &Union(&[Text, Null])),
                optional("isAuto", &Boolean),
                optional("isNoProject", &Boolean),
                optional("folders", &Union(&[List(&Text, usize::MAX), Null])),
                optional("sessionCount", &Integer),
                optional("lastActive", &Number),
                optional("totalTokens", &Integer),
                optional("totalCostUsd", &Number),
                optional("repos", &List(&Named(&ProjectTreeRepo::MODEL), usize::MAX)),
                optional(
                    "previewSessions",
                    &List(&Named(&ProjectTreeSession::MODEL), usize::MAX)
                ),
                optional("sessionIds", &List(&Text, usize::MAX)),
                optional("hasMore", &Union(&[Boolean, Null])),
                optional("nextCursor", &Union(&[Text, Null])),
                optional(
                    "shelfSessions",
                    &Union(&[List(&Named(&ProjectTreeSession::MODEL), usize::MAX), Null])
                )
            ],
            false
        )
    );
    wire_type!(
        RecordRepoItem,
        Object(
            &[
                required("root", &Text),
                optional("label", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        RepoDiscoveryPolicy,
        Object(
            &[
                required("enabled", &Boolean),
                required("roots", &List(&Text, usize::MAX)),
                required("exclude_paths", &List(&Text, usize::MAX))
            ],
            false
        )
    );
    wire_type!(
        RepoDiscoveryPolicyParams,
        Object(
            &[
                optional("enabled", &Union(&[Boolean, Null])),
                optional("roots", &Union(&[List(&Text, usize::MAX), Null])),
                optional("exclude_paths", &Union(&[List(&Text, usize::MAX), Null])),
                optional("repo_scan_enabled", &Union(&[Boolean, Null])),
                optional("repo_scan_roots", &Union(&[List(&Text, usize::MAX), Null])),
                optional(
                    "repo_scan_exclude_paths",
                    &Union(&[List(&Text, usize::MAX), Null])
                )
            ],
            false
        )
    );
    wire_type!(
        ProjectFolder,
        Object(
            &[
                required("path", &Text),
                optional("label", &Union(&[Text, Null])),
                optional("is_primary", &Boolean),
                optional("added_at", &Union(&[Integer, Null]))
            ],
            false
        )
    );
    wire_type!(
        ProjectTreeRepo,
        Object(
            &[
                required("id", &Text),
                required("label", &Text),
                optional("path", &Union(&[Text, Null])),
                optional("groups", &List(&Named(&ProjectTreeLane::MODEL), usize::MAX)),
                optional("sessionCount", &Integer)
            ],
            false
        )
    );
    wire_type!(
        ProjectTreeSession,
        Object(
            &[
                optional("title", &Union(&[Text, Null])),
                required("id", &Text),
                optional("preview", &Union(&[Text, Null])),
                optional("source", &Union(&[Text, Null])),
                optional("model", &Union(&[Text, Null])),
                optional("started_at", &Union(&[Number, Null])),
                optional("ended_at", &Union(&[Number, Null])),
                optional("last_active", &Union(&[Number, Null])),
                optional("message_count", &Integer),
                optional("tool_call_count", &Integer),
                optional("input_tokens", &Integer),
                optional("output_tokens", &Integer),
                optional("is_active", &Boolean),
                optional("cwd", &Union(&[Text, Null])),
                optional("git_branch", &Union(&[Text, Null])),
                optional("git_repo_root", &Union(&[Text, Null])),
                optional("project_id", &Union(&[Text, Null])),
                optional("parent_session_id", &Union(&[Text, Null])),
                optional("pinned", &Union(&[Boolean, Null])),
                optional("unread", &Union(&[Boolean, Null])),
                optional("archived", &Union(&[Boolean, Null])),
                optional("actual_cost_usd", &Union(&[Number, Null])),
                optional("estimated_cost_usd", &Union(&[Number, Null])),
                optional("handoff_platform", &Union(&[Text, Null])),
                optional("handoff_state", &Union(&[Text, Null])),
                optional("_lineage_root_id", &Union(&[Text, Null])),
                optional("_lineage_ids", &Union(&[List(&Text, usize::MAX), Null])),
                optional("continuation_kind", &Union(&[Text, Null])),
                optional("profile", &Union(&[Text, Null]))
            ],
            true
        )
    );
    wire_type!(
        ProjectTreeLane,
        Object(
            &[
                required("id", &Text),
                required("label", &Text),
                optional("path", &Union(&[Text, Null])),
                optional("isMain", &Boolean),
                optional("isKanban", &Boolean),
                optional("isGit", &Boolean),
                optional(
                    "sessions",
                    &List(&Named(&ProjectTreeSession::MODEL), usize::MAX)
                ),
                optional("sessionCount", &Union(&[Integer, Null]))
            ],
            false
        )
    );
}
