use super::{
    plugins_admission::{admit_plugin_set_change, AdmissionRefused, Publisher, Selection},
    plugins_discovery::{admitted, listed, Winners},
};
use serde_json::Value;
use std::{collections::BTreeSet, path::Path};

#[derive(Default, Debug, PartialEq, Eq)]
pub struct Change {
    pub turned_on: BTreeSet<String>,
    pub turned_off: BTreeSet<String>,
}

pub struct Picker<'a> {
    pub winners: &'a Winners,
    pub removed: &'a [Value],
    pub running: &'a BTreeSet<String>,
    pub initial: &'a BTreeSet<String>,
    pub chosen: &'a BTreeSet<String>,
}

pub fn persist_plugin_selection(
    publisher: &mut impl Publisher,
    home: &Path,
    selection: &mut Selection,
    picker: Picker<'_>,
) -> Result<Change, AdmissionRefused> {
    let change = Change {
        turned_on: picker.chosen.difference(picker.initial).cloned().collect(),
        turned_off: picker.initial.difference(picker.chosen).cloned().collect(),
    };
    if change == Change::default() {
        return Ok(change);
    }
    if selection
        .expected_config
        .as_deref()
        .is_none_or(|s| s.is_empty())
    {
        return Err(AdmissionRefused::SelectionRaced(
            "missing configuration revision".into(),
        ));
    }
    let mut enabled = selection.enabled.clone();
    let mut disabled = selection.disabled.clone();
    for key in change.turned_on.iter().chain(&change.turned_off) {
        let manifest = picker
            .winners
            .get(key)
            .ok_or_else(|| AdmissionRefused::SelectionRaced("plugin inventory changed".into()))?;
        let enable = change.turned_on.contains(key);
        if enable && !admitted(manifest, picker.removed) {
            return Err(AdmissionRefused::Refused("plugin not admitted".into()));
        }
        if !enable && listed(manifest, picker.winners, picker.running) {
            return Err(AdmissionRefused::Refused("plugin still in use".into()));
        }
        for set in [&mut enabled, &mut disabled] {
            set.remove(key);
            if !picker.winners.contains_key(&manifest.name) {
                set.remove(&manifest.name);
            }
        }
        if enable {
            enabled.insert(key.clone());
        } else {
            disabled.insert(key.clone());
        }
    }
    let proposal = Selection {
        enabled,
        disabled,
        active_plugins_dir: selection.active_plugins_dir.clone(),
        extra_dirs: selection.extra_dirs.clone(),
        expected_config: selection.expected_config.clone(),
        plugin: selection.plugin.clone(),
        settled: selection.settled.clone(),
    };
    admit_plugin_set_change(publisher, home, &proposal)?;
    *selection = proposal;
    Ok(change)
}

#[test]
fn failed_publish_preserves_selection() {
    use std::path::PathBuf;
    struct Reject;
    impl Publisher for Reject {
        fn resolve_authorized_dir(&self, p: &Path) -> Result<PathBuf, AdmissionRefused> {
            Ok(p.into())
        }
        fn candidate_members(
            &self,
            _: Option<&Path>,
            _: &BTreeSet<String>,
            _: &BTreeSet<String>,
            _: &[PathBuf],
        ) -> Result<Vec<PathBuf>, AdmissionRefused> {
            Ok(vec![])
        }
        fn publish_explicit(&mut self, _: &Value) -> Result<(), AdmissionRefused> {
            Err(AdmissionRefused::SelectionRaced("changed".into()))
        }
    }
    let winners = Winners::from([("exa".into(), super::plugins_discovery::sample("exa"))]);
    let mut selection = Selection {
        expected_config: Some("1".into()),
        ..Selection::default()
    };
    let result = persist_plugin_selection(
        &mut Reject,
        Path::new("home"),
        &mut selection,
        Picker {
            winners: &winners,
            removed: &[],
            running: &BTreeSet::new(),
            initial: &BTreeSet::new(),
            chosen: &BTreeSet::from(["exa".into()]),
        },
    );
    assert!(result.is_err());
    assert!(selection.enabled.is_empty());
}

/// Prepare one admission transaction. Never erase a spelling owned by
/// another exact key, or silently change a shared alias.
pub fn plan_toggle(
    entries: &[Value],
    entry: &Value,
    mut selection: Selection,
    enable: bool,
) -> Result<Option<Selection>, AdmissionRefused> {
    use super::plugin_identity::keyed_identity;
    let reject = || AdmissionRefused::Refused("invalid selection".into());
    let name = entry["name"].as_str().ok_or_else(reject)?;
    let key = entry["key"].as_str().unwrap_or(name);
    if selection
        .expected_config
        .as_deref()
        .is_none_or(str::is_empty)
        || selection.active_plugins_dir.is_some()
    {
        return Err(AdmissionRefused::SelectionRaced(
            "missing profile revision".into(),
        ));
    }
    let key_of = |e: &Value| {
        e["key"]
            .as_str()
            .or_else(|| e["name"].as_str())
            .unwrap_or_default()
            .to_owned()
    };
    let keys = entries.iter().map(key_of).collect::<BTreeSet<_>>();
    let mut aliases = keyed_identity(key, name, &keys);
    let leaf = key.rsplit('/').next().ok_or_else(reject)?;
    if !keys.contains(leaf) {
        aliases.insert(leaf.into());
    }
    let (target, opposing) = if enable {
        (&mut selection.enabled, &mut selection.disabled)
    } else {
        (&mut selection.disabled, &mut selection.enabled)
    };
    for other in entries {
        let id = key_of(other);
        if id == key {
            continue;
        }
        for spelling in [
            id.rsplit('/').next().unwrap_or_default(),
            other["name"].as_str().unwrap_or_default(),
        ] {
            if spelling != key && aliases.remove(spelling) && opposing.contains(spelling) {
                return Err(reject());
            }
        }
    }
    if target.contains(key)
        && opposing.is_disjoint(&aliases)
        && (enable || entry["disabled_by_update"] != true)
    {
        return Ok(None);
    }
    opposing.retain(|item| !aliases.contains(item));
    target.insert(key.into());
    selection.plugin = enable.then(|| key.into());
    selection.settled = aliases;
    Ok(Some(selection))
}
