//! Resolve locally served and explicitly configured room seats.
use super::{
    hosted_rooms::id,
    session_contract::{AuthorityRefusal, SessionResult},
};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

pub struct ServedProfile {
    pub name: String,
    pub home: PathBuf,
    pub retiring: bool,
    pub problem: Option<String>,
}
#[derive(Default)]
pub struct MemberRoster {
    pub homes: BTreeMap<String, PathBuf>,
    pub refused: BTreeMap<String, (&'static str, String, String)>,
    pub warnings: Vec<String>,
}
impl MemberRoster {
    pub fn refuse_unseatable(&self, members: &Value) -> SessionResult<()> {
        for (i, m) in members.as_array().into_iter().flatten().enumerate() {
            if m["target"].get("kind").is_some_and(|v| v != "local") {
                continue;
            }
            if let Some(name) = m["profile"].as_str() {
                if let Some((reason, field, detail)) = self.refused.get(name) {
                    return Err(AuthorityRefusal::with_context(
                        *reason,
                        Some(field),
                        Some(&format!("member {i} profile '{name}': {detail}")),
                    ));
                }
            }
        }
        Ok(())
    }
}
pub fn member_roster(
    own: &str,
    profile_id: &str,
    bots: &[ServedProfile],
    config: &Value,
    siblings: bool,
) -> MemberRoster {
    let mut result = MemberRoster::default();
    let mut served = BTreeMap::new();
    for bot in bots {
        if let Some(problem) = &bot.problem {
            result.refused.insert(
                bot.name.clone(),
                ("invalid_params", "members".into(), problem.clone()),
            );
        } else if !bot.retiring || bot.name == own {
            served.insert(bot.name.clone(), bot.home.clone());
        }
    }
    let blocked: BTreeSet<_> = result.refused.keys().cloned().collect();
    if !blocked.contains(own) {
        served
            .entry(own.to_owned())
            .or_insert_with(|| profile_id.into());
    }
    let mut seated = BTreeMap::new();
    for (name, home) in &served {
        if blocked.contains(name) {
            continue;
        }
        seated.insert(home.clone(), name.clone());
        if siblings || name == own {
            result.homes.insert(name.clone(), home.clone());
        } else {
            result.refused.insert(
                name.clone(),
                (
                    "permission_denied",
                    "members".into(),
                    "host scope required for an unconfigured sibling".into(),
                ),
            );
        }
    }
    let profiles = &config["hosted_rooms"]["profiles"];
    if !profiles.is_null() && !profiles.is_object() {
        result
            .warnings
            .push("hosted_rooms.profiles must be an object".into());
    }
    for (name, value) in profiles.as_object().into_iter().flatten() {
        if blocked.contains(name) {
            continue;
        }
        let target = PathBuf::from(value.as_str().unwrap_or_default());
        let field = format!("hosted_rooms.profiles.{name}");
        let err = if id(name, "profile").is_err() || !value.is_string() {
            Some(("invalid_params", "invalid profile or home"))
        } else if !target.is_absolute() || target.canonicalize().ok().as_ref() != Some(&target) {
            Some((
                "invalid_params",
                "home must be an absolute resolved directory",
            ))
        } else if served.get(name).is_some_and(|home| home != &target) {
            Some(("permission_denied", "profile served from another home"))
        } else if seated.get(&target).is_some_and(|seat| seat != name) {
            Some(("invalid_params", "duplicate home"))
        } else {
            None
        };
        if let Some((why, detail)) = err {
            result.warnings.push(format!("{field}: {detail}"));
            if !siblings || !served.contains_key(name) {
                result
                    .refused
                    .insert(name.clone(), (why, field, detail.into()));
            }
        } else {
            seated.insert(target.clone(), name.clone());
            result.homes.insert(name.clone(), target);
            result.refused.remove(name);
        }
    }
    result
}
