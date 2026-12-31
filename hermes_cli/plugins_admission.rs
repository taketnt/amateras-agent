//! Submit immutable selections to a separately authorized local publisher.
//! This layer never installs dependencies or edits the environment.
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

#[derive(Debug, PartialEq, Eq)]
pub enum AdmissionRefused {
    Refused(String),
    SelectionRaced(String),
    DependencyConflict {
        cause: String,
        plugin: Option<String>,
    },
}

impl std::fmt::Display for AdmissionRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refused(reason) | Self::SelectionRaced(reason) => f.write_str(reason),
            Self::DependencyConflict { cause, plugin } => {
                let who = match plugin.as_deref().filter(|v| !v.is_empty()) {
                    Some(id) => format!("Plugin '{id}'"),
                    None => "The plugin selection".to_owned(),
                };
                write!(
                    f,
                    "{who} conflicts with pinned dependencies. Resolver: {cause}"
                )
            }
        }
    }
}

impl std::error::Error for AdmissionRefused {}

#[derive(Default)]
pub struct Selection {
    pub enabled: BTreeSet<String>,
    pub disabled: BTreeSet<String>,
    pub active_plugins_dir: Option<PathBuf>,
    pub extra_dirs: Vec<PathBuf>,
    pub expected_config: Option<String>,
    pub plugin: Option<String>,
    pub settled: BTreeSet<String>,
}

pub trait Publisher {
    fn resolve_authorized_dir(&self, path: &Path) -> Result<PathBuf, AdmissionRefused>;
    fn candidate_members(
        &self,
        home: Option<&Path>,
        enabled: &BTreeSet<String>,
        disabled: &BTreeSet<String>,
        extra: &[PathBuf],
    ) -> Result<Vec<PathBuf>, AdmissionRefused>;
    /// Validate the expected revision and dependency union under the install lock.
    fn publish_explicit(&mut self, proposal: &Value) -> Result<(), AdmissionRefused>;
}

fn proposed_home(selection: &Selection) -> Result<Option<&Path>, AdmissionRefused> {
    selection
        .active_plugins_dir
        .as_deref()
        .map(|p| {
            p.parent()
                .ok_or_else(|| AdmissionRefused::Refused("invalid plugin directory".into()))
        })
        .transpose()
}

pub fn candidate_member_dirs(
    publisher: &impl Publisher,
    selection: &Selection,
) -> Result<Vec<PathBuf>, AdmissionRefused> {
    publisher.candidate_members(
        proposed_home(selection)?,
        &selection.enabled,
        &selection.disabled,
        &selection.extra_dirs,
    )
}

pub fn admit_plugin_set_change(
    publisher: &mut impl Publisher,
    profile_home: &Path,
    selection: &Selection,
) -> Result<(), AdmissionRefused> {
    let home =
        publisher.resolve_authorized_dir(proposed_home(selection)?.unwrap_or(profile_home))?;
    let extras = selection
        .extra_dirs
        .iter()
        .map(|p| publisher.resolve_authorized_dir(p))
        .collect::<Result<Vec<_>, _>>()?;
    if home.to_str().is_none() || extras.iter().any(|p| p.to_str().is_none()) {
        return Err(AdmissionRefused::Refused(
            "plugin paths must be UTF-8".into(),
        ));
    }
    let mut proposal = json!({
        "home":home, "enabled":selection.enabled, "disabled":selection.disabled,
        "extra_dirs":extras, "settled":selection.settled
    });
    if let Some(expected) = &selection.expected_config {
        proposal["expected_config"] = json!(expected);
    }
    publisher.publish_explicit(&proposal).map_err(|e| match e {
        AdmissionRefused::DependencyConflict { cause, .. } => {
            AdmissionRefused::DependencyConflict {
                cause,
                plugin: selection.plugin.clone(),
            }
        }
        other => other,
    })
}

crate::native::failure::named! {
    @ AdmissionRefused: ["RuntimeError", "Exception"],
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Host;
    impl Publisher for Host {
        fn resolve_authorized_dir(&self, p: &Path) -> Result<PathBuf, AdmissionRefused> {
            Ok(p.to_owned())
        }
        fn candidate_members(
            &self,
            home: Option<&Path>,
            _: &BTreeSet<String>,
            _: &BTreeSet<String>,
            extra: &[PathBuf],
        ) -> Result<Vec<PathBuf>, AdmissionRefused> {
            assert!(home.is_none());
            Ok(extra.to_vec())
        }
        fn publish_explicit(&mut self, proposal: &Value) -> Result<(), AdmissionRefused> {
            assert_eq!(proposal["enabled"], json!(["a", "z"]));
            assert_eq!(proposal["expected_config"], "rev");
            Err(AdmissionRefused::DependencyConflict {
                cause: "incompatible".into(),
                plugin: None,
            })
        }
    }

    #[test]
    fn deterministic_proposal_and_named_conflict() {
        let selection = Selection {
            enabled: BTreeSet::from(["z".into(), "a".into()]),
            expected_config: Some("rev".into()),
            plugin: Some("z".into()),
            ..Selection::default()
        };
        assert!(candidate_member_dirs(&Host, &selection).unwrap().is_empty());
        let err = admit_plugin_set_change(&mut Host, Path::new("profile"), &selection).unwrap_err();
        assert!(err.to_string().starts_with("Plugin 'z'"));
    }
}
