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
