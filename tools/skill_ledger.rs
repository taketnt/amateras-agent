use super::{skill_provenance::Origin, skills_guard::content_hash, skills_hub_models::Files};
pub fn derive_actor(origin: Origin, actor: Option<&str>) -> &str {
    match actor {
        Some(s @ ("user" | "curator" | "agent")) => s,
        _ if origin.automatic() => "curator",
        _ => "agent",
    }
}
#[derive(Debug, PartialEq, Eq)]
pub struct Change {
    pub name: String,
    pub actor: String,
    pub before: Option<String>,
    pub after: String,
}
pub fn change(origin: Origin, name: &str, old: Option<&Files>, new: &Files) -> Change {
    Change {
        name: name.into(),
        actor: derive_actor(origin, None).into(),
        before: old.map(content_hash),
        after: content_hash(new),
    }
}

pub fn matches_package_restore_actions(value: &str) -> bool {
    matches!(value, "delete" | "archive" | "purge")
}

crate::native::patterns::compiled!(
    BACKUP_ID_PATTERN,
    r#"^\d{4}-\d{2}-\d{2}T\d{2}-\d{2}-\d{2}Z(-\d{2})?$"#
);

crate::native::patterns::compiled!(ARCHIVE_TS_SUFFIX_PATTERN, r#"^(.+)-\d{14}$"#);

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        action,
        after || [],
        before || [],
        evidence || {},
    }
    Row {
        action,
        after || [],
        before || [],
        skill,
    }
}

pub const DEFAULT_LEDGER_MAX_BYTES: usize = 5 * 1024 * 1024;
pub const BLOB_GC_GRACE_SECS: usize = 3600;

crate::native::inputs::required! {
    Entry {
        id,
    }
    Item {
        path,
    }
    Row {
        before,
    }
}

crate::native::inputs::checks! {
    Entry {
        action_is_purge ["action"] eq => "purge",
    }
    Row {
        action_is_not_pre_rollback ["action"] ne => "pre-rollback",
    }
}
