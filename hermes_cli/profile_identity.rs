use super::{
    home_layout::{HomeLayout, ProfileState},
    profiles::{normalize_profile_name, validate_profile_name},
};
use serde_json::{json, Value};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target<'a> {
    Checkpoints,
    KanbanOwners,
    LiveGateway,
    ExistingStore(&'a Path),
}

fn named(name: &str) -> Result<String, String> {
    let name = normalize_profile_name(name)?;
    validate_profile_name(&name)?;
    if name == "default" {
        return Err("identity changes require a named profile".into());
    }
    Ok(name)
}

/// The caller holds the profile lifecycle lock and supplies authenticated
/// gateway or existing-store operations. Never fall back while the mux is live.
pub fn update_identity(
    root: &Path,
    old: &str,
    new: Option<&str>,
    live_mux: bool,
    mut apply: impl FnMut(Target<'_>, &str, Option<&str>) -> Result<(), String>,
) -> Result<(), Vec<String>> {
    let old = named(old).map_err(|e| vec![e])?;
    let new = new.map(named).transpose().map_err(|e| vec![e])?;
    let layout =
        HomeLayout::for_profile(root, new.as_deref().unwrap_or(&old)).map_err(|e| vec![e])?;
    if new.is_some() {
        if !layout.home().is_dir() || new.as_ref() == Some(&old) {
            return Err(vec!["missing or unchanged destination profile".into()]);
        }
    } else if !matches!(
        layout.profile_state(),
        ProfileState::Absent | ProfileState::Retired | ProfileState::RetiredShell
    ) {
        return Err(vec!["profile deletion has not completed".into()]);
    }
    let mut errors = Vec::new();
    let mut run = |target| {
        if let Err(e) = apply(target, &old, new.as_deref()) {
            errors.push(e);
        }
    };
    if new.is_some() {
        run(Target::Checkpoints);
        run(Target::KanbanOwners);
    }
    if live_mux {
        run(Target::LiveGateway);
    } else {
        run(Target::ExistingStore(root));
        run(Target::ExistingStore(layout.home()));
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

pub fn record_profile_rename(meta: &mut Value, old: &str) -> Result<(), String> {
    let old = named(old)?;
    let map = meta.as_object_mut().ok_or("invalid profile metadata")?;
    let history = map
        .entry("previous_names")
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .ok_or("invalid previous names")?;
    if !history.iter().any(|v| v.as_str() == Some(old.as_str())) {
        history.push(Value::String(old));
    }
    Ok(())
}

#[test]
fn history_is_idempotent() {
    let mut meta = json!({});
    record_profile_rename(&mut meta, "Alice").unwrap();
    record_profile_rename(&mut meta, "alice").unwrap();
    assert_eq!(meta["previous_names"], json!(["alice"]));
    assert!(record_profile_rename(&mut meta, "default").is_err());
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Answer {
        detail,
        error,
        message,
        ok,
    }
}

crate::native::inputs::required! {
    Result {
        errors,
        migrated,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Answer {
        error_or_message_or_detail ["error", "message", "detail"],
    }
}

crate::native::inputs::checks! {
    Answer {
        ok_is_true ["ok"] eq => true,
    }
}
