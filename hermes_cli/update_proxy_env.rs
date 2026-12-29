//! Restore user settings before launching long-running services after an update.
use std::collections::{BTreeMap, BTreeSet};

pub const MARKER: &str = "AMATERAS_UPDATE_SYSTEM_PROXY";
pub const SAVED_PREFIX: &str = "AMATERAS_UPDATE_USER_";
const ADDED: [&str; 6] = [
    "HTTPS_PROXY",
    "https_proxy",
    "HTTP_PROXY",
    "http_proxy",
    "NO_PROXY",
    "no_proxy",
];
const BYPASS: [&str; 2] = ["NO_PROXY", "no_proxy"];
pub type Env = BTreeMap<String, String>;
pub type Published = BTreeMap<String, BTreeSet<String>>;

fn published(values: &Published, key: &str, value: &str) -> bool {
    values
        .get(&key.to_ascii_lowercase())
        .is_some_and(|set| set.contains(value))
}

pub fn restore_user_proxy_env(env: &mut Env, values: &Published) {
    let marker = env.remove(MARKER).unwrap_or_default();
    for name in marker.split(',') {
        if ADDED.contains(&name) && !env.get(name).is_some_and(|v| published(values, name, v)) {
            env.remove(name);
        }
    }
    for key in BYPASS {
        if let Some(saved) = env.remove(&format!("{SAVED_PREFIX}{key}")) {
            if !env.get(key).is_some_and(|v| published(values, key, v)) {
                env.insert(key.into(), saved);
            }
        }
    }
}

fn entries(raw: &str) -> impl Iterator<Item = &str> {
    raw.split(',').map(str::trim).filter(|s| !s.is_empty())
}

pub fn prefer_dotenv_proxy_env(env: &mut Env, values: &Published) {
    if !env.contains_key(MARKER) {
        return;
    }
    if ["https_proxy", "http_proxy", "all_proxy"]
        .iter()
        .any(|&key| values.get(key).is_some_and(|set| !set.is_empty()))
    {
        restore_user_proxy_env(env, values);
        return;
    }
    let Some(user) = BYPASS
        .iter()
        .filter_map(|&key| env.get(key))
        .find(|s| published(values, "no_proxy", s))
    else {
        return;
    };
    if entries(user).any(|s| s == "*") {
        restore_user_proxy_env(env, values);
        return;
    }
    let original: BTreeSet<_> = BYPASS
        .iter()
        .filter_map(|key| env.get(&format!("{SAVED_PREFIX}{key}")))
        .flat_map(|s| entries(s))
        .collect();
    let mut seen = BTreeSet::new();
    let added = BYPASS
        .iter()
        .filter_map(|&key| env.get(key))
        .filter(|&s| s != user)
        .flat_map(|s| entries(s))
        .filter(|s| !original.contains(*s));
    let merged = entries(user)
        .chain(added)
        .filter(|s| seen.insert(*s))
        .collect::<Vec<_>>()
        .join(",");
    for key in BYPASS {
        if let Some(value) = env.get_mut(key) {
            value.clone_from(&merged);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_config_and_unrelated_keys_survive() {
        let mut env = Env::from([
            (MARKER.into(), "HTTP_PROXY,PATH,NO_PROXY".into()),
            ("HTTP_PROXY".into(), "system".into()),
            ("PATH".into(), "keep".into()),
            ("NO_PROXY".into(), "*".into()),
            (format!("{SAVED_PREFIX}NO_PROXY"), "old".into()),
        ]);
        let user = Published::from([("no_proxy".into(), BTreeSet::from(["*".into()]))]);
        prefer_dotenv_proxy_env(&mut env, &user);
        assert_eq!(env.len(), 2);
        assert_eq!(env["NO_PROXY"], "*");
        assert_eq!(env["PATH"], "keep");
    }
}
