//! Classify user-role rows independently of model output or transport metadata.
use super::{
    display_kinds::is_machinery, timestamps::strip_leading_timestamp_prefixes,
    turn_spans::span_texts,
};
use crate::utils::text::whitespace;
use serde_json::{json, Value};

pub const MERGED_TURN_PREFIX: &str = "_merged_turn_prefix";
pub const MERGED_TURN_SPANS: &str = "_merged_turn_spans";
pub const EXTRA_RUNTIME_USER_PREFIXES: [&str; 3] = [
    "[System: The active model for this chat has changed to ",
    "Cronjob Response: ",
    "[System note: the language server reported problems in files you edited this turn,",
];
const TODO: &str = "[Your active task list was preserved across context compression]";

#[derive(Default, Debug, PartialEq, Eq)]
pub struct UserRowProvenance {
    pub is_synthetic: bool,
    pub human_text: String,
    pub has_merged_human: bool,
    pub explicit_user: bool,
    pub is_summary: bool,
}

pub fn row_provenance_tag(message: &Value) -> &'static str {
    match message["display_metadata"]["presentation"].as_str() {
        Some("user") => "user",
        Some("notice") => "notice",
        _ if is_machinery(message) => "notice",
        _ => "legacy",
    }
}

pub fn is_delegation_text(text: &str) -> bool {
    strip_leading_timestamp_prefixes(text.trim_start_matches(whitespace))
        .trim_start_matches(whitespace)
        .starts_with("[ASYNC DELEGATION")
}

/// The caller supplies the runtime text recognizer shared with the conversation layer.
pub fn can_fold_user_sources(
    left: &Value,
    right: &Value,
    is_runtime: impl Fn(&str) -> bool,
) -> bool {
    for (i, row) in [left, right].into_iter().enumerate() {
        let tag = row_provenance_tag(row);
        if tag == "notice" {
            return i == 0
                && right["_todo_snapshot_synthetic"] == true
                && row_provenance_tag(right) == "legacy"
                && right.get(MERGED_TURN_PREFIX).is_none()
                && right["content"]
                    .as_str()
                    .is_some_and(|s| s.starts_with(TODO));
        }
        let raw = row["content"].as_str().unwrap_or_default();
        let text = strip_leading_timestamp_prefixes(raw.trim_start_matches(whitespace))
            .trim_matches(whitespace);
        if tag == "legacy" && (row["display_kind"] == "model_switch" || text.starts_with(TODO)) {
            continue;
        }
        if is_runtime(text) || is_delegation_text(text) {
            return false;
        }
    }
    true
}

pub fn reconcile_merged_display_identity(
    target: &mut Value,
    absorbed: &Value,
    db_persisted_marker: &str,
) {
    let marked = |v: &Value| v["display_kind"].as_str().is_some_and(|s| !s.is_empty());
    if !marked(target) || marked(absorbed) {
        return;
    }
    let row = target.as_object_mut().unwrap();
    row.remove("display_kind");
    row.remove(db_persisted_marker);
    if !absorbed["_row_id"].is_null() {
        if let Some(marker) = row
            .get("_row_id")
            .filter(|v| v.is_i64() || v.is_u64())
            .cloned()
        {
            if let Some(ids) = row
                .entry("_absorbed_row_ids")
                .or_insert_with(|| json!([]))
                .as_array_mut()
            {
                if !ids.contains(&marker) {
                    ids.push(marker)
                }
            }
        }
        row.insert("_row_id".into(), absorbed["_row_id"].clone());
    }
}

pub fn merged_text_constituents<'a>(message: &Value, content: &'a str) -> Option<Vec<&'a str>> {
    if let Some(parts) = span_texts(message, content) {
        return Some(parts);
    }
    let prefix = message[MERGED_TURN_PREFIX]
        .as_str()
        .filter(|s| !s.is_empty())?;
    let rest = content.strip_prefix(prefix)?.strip_prefix("\n\n")?;
    Some(vec![&content[..prefix.len()], rest])
}

pub fn project_human_constituents(
    message: &Value,
    content_to_text: impl Fn(&Value) -> String,
    is_runtime: impl Fn(&str) -> bool,
) -> (String, bool, bool) {
    let content = &message["content"];
    match row_provenance_tag(message) {
        "user" => return (content_to_text(content), false, true),
        "notice" => return (String::new(), false, false),
        _ => {}
    }
    if let Some(parts) = content
        .as_str()
        .and_then(|s| merged_text_constituents(message, s))
    {
        let human = parts
            .into_iter()
            .filter(|s| !s.trim_matches(whitespace).is_empty() && !is_runtime(s))
            .collect::<Vec<_>>()
            .join("\n\n");
        let merged = !human.trim_matches(whitespace).is_empty();
        return (human, merged, false);
    }
    let raw = content_to_text(content);
    (
        if is_runtime(&raw) { String::new() } else { raw },
        false,
        false,
    )
}

pub fn classify_user_row_provenance(
    message: &Value,
    is_summary: impl Fn(&Value) -> bool,
    content_to_text: impl Fn(&Value) -> String,
    is_runtime: impl Fn(&str) -> bool,
) -> UserRowProvenance {
    if message["role"] != "user" {
        return UserRowProvenance::default();
    }
    if is_summary(message) {
        return UserRowProvenance {
            is_summary: true,
            is_synthetic: true,
            ..Default::default()
        };
    }
    let (human_text, has_merged_human, explicit_user) =
        project_human_constituents(message, &content_to_text, is_runtime);
    let is_synthetic = !has_merged_human
        && !explicit_user
        && (row_provenance_tag(message) == "notice"
            || (human_text.trim_matches(whitespace).is_empty()
                && !content_to_text(&message["content"])
                    .trim_matches(whitespace)
                    .is_empty()));
    UserRowProvenance {
        is_synthetic,
        human_text: if is_synthetic {
            String::new()
        } else {
            human_text
        },
        has_merged_human,
        explicit_user,
        is_summary: false,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    UserRowProvenance {
        is_synthetic,
        human_text,
        has_merged_human,
        explicit_user => false,
        is_summary => false,
    }
}

crate::native::inputs::fields! {
    Message {
        content,
        display_kind,
        display_metadata,
        role,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        content => "",
        display_kind,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Target {
        display_kind,
        row_id ["_row_id"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Absorbed {
        display_kind,
        row_id ["_row_id"],
    }
    Right {
        content => "",
        todo_snapshot_synthetic ["_todo_snapshot_synthetic"],
    }
}

crate::native::inputs::edits! {
    Target {
        pop_display_kind remove ["display_kind"] => null,
        setdefault_absorbed_row_ids insert ["_absorbed_row_ids"] => [],
    }
}

crate::native::inputs::assign! {
    Target {
        set_row_id ["_row_id"],
    }
}

crate::native::inputs::checks! {
    Absorbed {
        has_display_kind ["display_kind"] truthy,
        row_id_is_not_null ["_row_id"] ne => null,
    }
    Message {
        role_is_not_user ["role"] ne => "user",
    }
    Right {
        todo_snapshot_synthetic_is_true ["_todo_snapshot_synthetic"] eq => true,
    }
    Row {
        display_kind_is_model_switch ["display_kind"] eq => "model_switch",
    }
    Target {
        has_display_kind ["display_kind"] truthy,
    }
}

crate::native::inputs::normalized! {
    Message {
        content_strip ["content"] trim false false,
    }
    Row {
        content_lstrip ["content"] trim_start false false => "",
    }
}

#[cfg(test)]
mod compatibility_tests {
    use super::*;
    #[test]
    fn delegation_after_prefix() {
        assert!(is_delegation_text(
            "\u{1f}[2026-12-30Tnow]\u{1e}[ASYNC DELEGATION result]"
        ));
    }
}
