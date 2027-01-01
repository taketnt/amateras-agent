//! Fold named s6 intents into a single root gateway.
use std::time::Duration;

pub const AUTOSTART_STATES: &[&str] = &["running"];

#[derive(Debug, PartialEq, Eq)]
pub struct FoldDecision {
    pub folded: Vec<String>,
    pub root_should_start: bool,
}

pub fn fold_named_slot_intent<'a>(
    default: Option<&str>,
    named: impl IntoIterator<Item = (&'a str, Option<&'a str>)>,
) -> FoldDecision {
    let mut folded: Vec<String> = named
        .into_iter()
        .filter(|(_, state)| *state == Some("running"))
        .map(|(name, _)| name.to_owned())
        .collect();
    folded.sort();
    FoldDecision {
        root_should_start: default == Some("running") || !folded.is_empty(),
        folded,
    }
}

pub fn named_slot_name(profile: &str) -> Result<String, String> {
    if profile.is_empty()
        || profile.starts_with('.')
        || !profile
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.'))
    {
        return Err("invalid profile".into());
    }
    Ok(format!("gateway-{profile}"))
}

/// Local supervisor operations only. Implementations must bind operations to their owned scandir.
pub trait Manager {
    fn authorize(&self, slot: &str, action: &str) -> bool;
    fn is_running(&self, slot: &str) -> Result<bool, String>;
    fn stop(&mut self, slot: &str) -> Result<(), String>;
    fn wait_down(&self, slot: &str, timeout: Duration) -> Result<(), String>;
    /// Use a no-follow directory handle and exclusive marker creation. Unlink the marker
    /// itself on removal or a dangling symlink; preserve an existing effective marker.
    fn set_down_marker(&mut self, slot: &str, down: bool) -> Result<(), String>;
    fn start(&mut self, slot: &str) -> Result<(), String>;
    fn restart(&mut self, slot: &str) -> Result<(), String>;
}

pub fn slot_is_up(profile: &str, manager: &impl Manager) -> bool {
    profile != "default"
        && named_slot_name(profile).is_ok_and(|slot| {
            manager.authorize(&slot, "status") && manager.is_running(&slot).unwrap_or(false)
        })
}

pub fn running_named_slots(profiles: &[String], manager: &impl Manager) -> Vec<String> {
    profiles
        .iter()
        .filter(|profile| slot_is_up(profile, manager))
        .cloned()
        .collect()
}

pub fn park_named_slot(profile: &str, manager: &mut impl Manager) -> Result<(), String> {
    let slot = named_slot_name(profile)?;
    if profile == "default" || !manager.authorize(&slot, "park") {
        return Err("permission_denied".into());
    }
    if manager.is_running(&slot)? {
        manager.stop(&slot)?;
        let _ = manager.wait_down(&slot, Duration::from_secs(15));
    }
    manager.set_down_marker(&slot, true)?;
    if manager.is_running(&slot)? {
        return Err("gateway slot still running".into());
    }
    Ok(())
}

pub fn bring_root_slot_up(manager: &mut impl Manager) -> Result<&'static str, String> {
    let slot = named_slot_name("default")?;
    if !manager.authorize(&slot, "status") {
        return Err("permission_denied".into());
    }
    let running = manager.is_running(&slot)?;
    if !manager.authorize(&slot, if running { "restart" } else { "start" }) {
        return Err("permission_denied".into());
    }
    manager.set_down_marker(&slot, false)?;
    if running {
        manager.restart(&slot)?;
        Ok("restarted the root gateway slot (s6)")
    } else {
        manager.start(&slot)?;
        Ok("started the root gateway slot (s6)")
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    FoldDecision {
        folded,
        root_should_start,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folds_only_running_in_name_order() {
        let fold = fold_named_slot_intent(
            None,
            [
                ("z", Some("running")),
                ("a", Some("running")),
                ("b", Some("starting")),
            ],
        );
        assert_eq!(fold.folded, ["a", "z"]);
        assert!(fold.root_should_start);
        assert!(!fold_named_slot_intent(Some("startup_failed"), [("x", None)]).root_should_start);
    }

    #[test]
    fn slots_cannot_escape() {
        assert!(named_slot_name("../x").is_err());
        assert_eq!(named_slot_name("default").unwrap(), "gateway-default");
    }
}
