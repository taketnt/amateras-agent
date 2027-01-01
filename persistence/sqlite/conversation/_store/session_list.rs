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

crate::native::inputs::fields! {
    @module option_inputs;
    Merged {
        title,
    }
}

crate::native::inputs::assign! {
    Merged {
        set_continuation_kind ["continuation_kind"] => "compression",
        set_lineage_ids ["_lineage_ids"],
        set_lineage_root_id ["_lineage_root_id"],
        set_title ["title"],
    }
}

crate::native::inputs::checks! {
    Merged {
        title_is_null ["title"] eq => null,
    }
}

#[cfg(test)]
mod sqlite_tests {
    use super::*;
    #[test]
    fn projection_preserves_root_order_and_uses_nearest_title() {
        let mut rows = [
            json!({"id":"a","started_at":1,"title":"first","end_reason":"compression"}),
            json!({"id":"other"}),
        ];
        let chains = HashMap::from([("a".into(), vec!["a".into(), "b".into(), "c".into()])]);
        let tips = HashMap::from([(
            "c".into(),
            json!({"id":"c","title":null,"started_at":3,"preview":"new","end_reason":null}),
        )]);
        project_compression_tips(
            &mut rows,
            &chains,
            &tips,
            &HashMap::from([("b".into(), "middle".into())]),
        );
        assert_eq!(rows[0]["id"], "c");
        assert_eq!(rows[0]["started_at"], 1);
        assert_eq!(rows[0]["title"], "middle");
        assert_eq!(rows[0]["_lineage_ids"], json!(["a", "b", "c"]));
        assert_eq!(rows[1], json!({"id":"other"}));
    }
}
