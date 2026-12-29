use serde_json::{json, Value};
use std::collections::HashMap;

pub fn project_compression_tips(
    sessions: &mut [Value],
    chains: &HashMap<String, Vec<String>>,
    tips: &HashMap<String, Value>,
    titles: &HashMap<String, String>,
) {
    for row in sessions {
        if row["end_reason"] != "compression" {
            continue;
        }
        let Some(root) = row["id"].as_str().map(str::to_owned) else {
            continue;
        };
        let Some(chain) = chains.get(&root).filter(|chain| {
            chain.len() > 1 && chain.first() == Some(&root) && chain.last() != Some(&root)
        }) else {
            continue;
        };
        let Some(tip) = chain.last().and_then(|id| tips.get(id)) else {
            continue;
        };
        let prior = row["title"].clone();
        for name in [
            "id",
            "ended_at",
            "end_reason",
            "message_count",
            "tool_call_count",
            "title",
            "last_active",
            "preview",
            "model",
            "system_prompt",
            "cwd",
            "git_branch",
            "git_repo_root",
            "transcript_revision",
            "turn_started_at",
        ] {
            if let Some(value) = tip.get(name) {
                row[name] = value.clone();
            }
        }
        if row["title"].is_null() {
            row["title"] = chain
                .iter()
                .rev()
                .skip(1)
                .filter_map(|id| titles.get(id))
                .find(|s| !s.is_empty())
                .map(|s| json!(s))
                .unwrap_or(prior);
        }
        row["_lineage_root_id"] = root.into();
        row["_lineage_ids"] = json!(chain);
        row["continuation_kind"] = "compression".into();
    }
}
