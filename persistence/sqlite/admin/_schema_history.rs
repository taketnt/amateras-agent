//! Historical source-table layouts for recovery. These are not live schema migrations.
use std::collections::{HashMap, VecDeque};
pub type Layout = Vec<&'static str>;
enum Edit {
    Add(&'static str, Option<&'static str>),
    Remove(&'static str),
}

pub fn declared_snapshots(table: &str) -> Option<Vec<Layout>> {
    use Edit::*;
    let (base, events): (&[&'static str], &[&[Edit]]) = match table {
        "sessions" => (
            &[
                "id",
                "source",
                "user_id",
                "model",
                "model_config",
                "system_prompt",
                "parent_session_id",
                "started_at",
                "ended_at",
                "end_reason",
                "message_count",
                "tool_call_count",
                "input_tokens",
                "output_tokens",
            ],
            &[
                &[Add("title", Some("output_tokens"))],
                &[
                    Add("cache_read_tokens", Some("output_tokens")),
                    Add("cache_write_tokens", Some("cache_read_tokens")),
                    Add("reasoning_tokens", Some("cache_write_tokens")),
                    Add("billing_provider", Some("reasoning_tokens")),
                    Add("billing_base_url", Some("billing_provider")),
                    Add("billing_mode", Some("billing_base_url")),
                    Add("estimated_cost_usd", Some("billing_mode")),
                    Add("actual_cost_usd", Some("estimated_cost_usd")),
                    Add("cost_status", Some("actual_cost_usd")),
                    Add("cost_source", Some("cost_status")),
                    Add("pricing_version", Some("cost_source")),
                ],
                &[Add("api_call_count", Some("title"))],
                &[
                    Add("handoff_pending", Some("api_call_count")),
                    Add("handoff_platform", Some("handoff_pending")),
                ],
                &[
                    Remove("handoff_pending"),
                    Add("handoff_state", Some("api_call_count")),
                    Add("handoff_error", Some("handoff_platform")),
                ],
                &[Add("cwd", Some("reasoning_tokens"))],
                &[Add("rewind_count", Some("handoff_error"))],
                &[Add("archived", Some("rewind_count"))],
                &[
                    Add("git_branch", Some("cwd")),
                    Add("git_repo_root", Some("git_branch")),
                ],
                &[
                    Add("session_key", Some("user_id")),
                    Add("chat_id", Some("session_key")),
                    Add("chat_type", Some("chat_id")),
                    Add("thread_id", Some("chat_type")),
                ],
                &[
                    Add("compression_failure_cooldown_until", Some("handoff_error")),
                    Add(
                        "compression_failure_error",
                        Some("compression_failure_cooldown_until"),
                    ),
                ],
                &[
                    Add("display_name", Some("thread_id")),
                    Add("origin_json", Some("display_name")),
                    Add("expiry_finalized", Some("origin_json")),
                ],
                &[Add(
                    "compression_fallback_streak",
                    Some("compression_failure_error"),
                )],
                &[Add("profile_name", Some("compression_fallback_streak"))],
                &[Add(
                    "compression_ineffective_count",
                    Some("compression_fallback_streak"),
                )],
                &[Add("pinned", Some("archived"))],
                &[
                    Add("last_activity_at", Some("title")),
                    Add("last_activity_description", Some("last_activity_at")),
                    Add(
                        "last_activity_provenance",
                        Some("last_activity_description"),
                    ),
                ],
                &[
                    Remove("last_activity_at"),
                    Remove("last_activity_description"),
                    Remove("last_activity_provenance"),
                ],
                &[
                    Add("last_activity_at", Some("title")),
                    Add("last_activity_description", Some("last_activity_at")),
                    Add(
                        "last_activity_provenance",
                        Some("last_activity_description"),
                    ),
                ],
                &[Add("system_prompt_hash", Some("system_prompt"))],
                &[Add("last_read_at", Some("pinned"))],
                &[Add("title_source", Some("title"))],
                &[Add("hidden", Some("pinned"))],
                &[Add("git_metadata_generation", Some("git_repo_root"))],
                &[Add(
                    "compression_recovery_deadline",
                    Some("compression_ineffective_count"),
                )],
                &[Add("tool_names", Some("last_read_at"))],
                &[Add("transport_profile", Some("profile_name"))],
                &[Add(
                    "compression_overload_streak",
                    Some("compression_recovery_deadline"),
                )],
                &[Add("created_source", Some("source"))],
                &[Add("auto_archived", Some("archived"))],
                &[
                    Add("runtime_revision", Some("id")),
                    Add("runtime_generation", Some("runtime_revision")),
                ],
                &[Add("transcript_revision", Some("tool_names"))],
                &[Add("prompt_cache_clock", Some("transcript_revision"))],
                &[Add("project_id", Some("prompt_cache_clock"))],
                &[Add("turn_started_at", Some("last_activity_provenance"))],
            ],
        ),
        "messages" => (
            &[
                "id",
                "session_id",
                "role",
                "content",
                "tool_call_id",
                "tool_calls",
                "tool_name",
                "timestamp",
                "token_count",
            ],
            &[
                &[Add("finish_reason", Some("token_count"))],
                &[
                    Add("reasoning", Some("finish_reason")),
                    Add("reasoning_details", Some("reasoning")),
                    Add("codex_reasoning_items", Some("reasoning_details")),
                ],
                &[Add("reasoning_content", Some("reasoning"))],
                &[Add("codex_message_items", Some("codex_reasoning_items"))],
                &[Add("platform_message_id", Some("codex_message_items"))],
                &[Add("observed", Some("platform_message_id"))],
                &[Add("active", Some("observed"))],
                &[Add("anthropic_content_blocks", Some("reasoning_details"))],
                &[Remove("anthropic_content_blocks")],
                &[Add("compacted", Some("active"))],
                &[Add("effect_disposition", Some("tool_name"))],
                &[Add("api_content", Some("compacted"))],
                &[
                    Add("display_kind", Some("api_content")),
                    Add("display_metadata", Some("display_kind")),
                ],
                &[Add("_compressed_summary", Some("observed"))],
                &[
                    Add("display_identity", Some("display_metadata")),
                    Add("display_order", Some("display_identity")),
                ],
                &[
                    Add("message_uid", Some("display_order")),
                    Add("absorbed_message_uids", Some("message_uid")),
                    Add("tool_call_uids", Some("absorbed_message_uids")),
                    Add("tool_call_uid", Some("tool_call_uids")),
                ],
            ],
        ),
        "session_model_usage" => (
            &[
                "session_id",
                "model",
                "billing_provider",
                "billing_base_url",
                "api_call_count",
                "input_tokens",
                "output_tokens",
                "cache_read_tokens",
                "cache_write_tokens",
                "reasoning_tokens",
                "estimated_cost_usd",
                "first_seen",
                "last_seen",
            ],
            &[
                &[
                    Add("billing_mode", Some("billing_base_url")),
                    Add("actual_cost_usd", Some("estimated_cost_usd")),
                    Add("cost_status", Some("actual_cost_usd")),
                    Add("cost_source", Some("cost_status")),
                ],
                &[Add("task", Some("billing_mode"))],
            ],
        ),
        _ => return None,
    };
    let mut columns = base.to_vec();
    let mut snapshots = vec![columns.clone()];
    for event in events {
        for edit in *event {
            match edit {
                Remove(name) => {
                    columns.remove(columns.iter().position(|c| c == name)?);
                }
                Add(name, after) => {
                    let pos = match after {
                        Some(col) => columns.iter().position(|c| c == col)? + 1,
                        None => 0,
                    };
                    columns.insert(pos, *name);
                }
            }
        }
        snapshots.push(columns.clone());
    }
    Some(snapshots)
}
pub fn current_declared_columns(table: &str) -> Option<Layout> {
    declared_snapshots(table)?.pop()
}

/// The visitor may stop at a match. Reject incompatible prefixes early to bound the search.
pub fn reachable_physical_layouts(
    table: &str,
    mut accept: impl FnMut(&[&str], usize) -> bool,
    mut visit: impl FnMut(&[&str]) -> bool,
) -> Option<()> {
    let snapshots = declared_snapshots(table)?;
    let mut seen = HashMap::new();
    let mut frontier = VecDeque::new();
    for (i, layout) in snapshots.iter().enumerate() {
        if !seen.contains_key(layout) && accept(layout, 0) {
            if !visit(layout) {
                return Some(());
            }
            seen.insert(layout.clone(), i);
            frontier.push_back((layout.clone(), i));
        }
    }
    while let Some((layout, i)) = frontier.pop_front() {
        for (later, snapshot) in snapshots.iter().enumerate().skip(i + 1) {
            let mut candidate = layout.clone();
            candidate.extend(snapshot.iter().copied().filter(|k| !layout.contains(k)));
            if candidate.len() == layout.len()
                || seen.get(&candidate).is_some_and(|p| *p <= later)
                || !accept(&candidate, layout.len())
            {
                continue;
            }
            if !visit(&candidate) {
                return Some(());
            }
            seen.insert(candidate.clone(), later);
            frontier.push_back((candidate, later));
        }
    }
    Some(())
}
