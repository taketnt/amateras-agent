use super::agent_init_memory_provider::ProviderWarnings;
use std::path::{Path, PathBuf};

pub struct PluginDependencies {
    pub name: String,
    pub key: String,
    pub bundled: bool,
    pub load_failed: bool,
    pub missing: Vec<String>,
    pub checked_environment: Option<Vec<PathBuf>>,
}

pub fn warn_dependency_blocked_plugins(
    plugins: &mut [PluginDependencies],
    home: &Path,
    environment: &[PathBuf],
    warnings: &mut ProviderWarnings,
    log_only: bool,
    mut inspect: impl FnMut(&PluginDependencies) -> Vec<String>,
    mut say: impl FnMut(&str),
) {
    let kind = if log_only {
        "plugin-dependencies-log"
    } else {
        "plugin-dependencies"
    };
    for plugin in plugins.iter_mut().filter(|p| !p.bundled) {
        let key = if plugin.key.is_empty() {
            &plugin.name
        } else {
            &plugin.key
        };
        if warnings.already_warned(home, key, kind) {
            continue;
        }
        let name = if plugin.name.is_empty() {
            key
        } else {
            &plugin.name
        };
        if !plugin.missing.is_empty() || plugin.checked_environment.as_deref() != Some(environment)
        {
            plugin.missing = inspect(plugin);
            plugin.checked_environment = Some(environment.to_vec());
        }
        if plugin.missing.is_empty() {
            continue;
        }
        let state = if plugin.load_failed {
            "failed to load"
        } else {
            "will fail when used"
        };
        warnings.warn_once(
            home,
            key,
            kind,
            &format!(
                "Plugin '{name}' {state}. Missing dependencies: {}. Install them and restart Amateras.",
                plugin.missing.join(", ")
            ),
            &mut say,
        );
    }
}

#[test]
fn warned_plugins_skip_inspection_per_home_and_channel() {
    let mut plugins = [PluginDependencies {
        name: "Display".into(),
        key: "id".into(),
        bundled: false,
        load_failed: true,
        missing: vec![],
        checked_environment: None,
    }];
    let mut warnings = ProviderWarnings::default();
    let mut checks = 0;
    let mut notices = Vec::new();
    for (home, log) in [
        ("a", true),
        ("a", true),
        ("a", false),
        ("a", false),
        ("b", false),
    ] {
        warn_dependency_blocked_plugins(
            &mut plugins,
            Path::new(home),
            &[],
            &mut warnings,
            log,
            |_| {
                checks += 1;
                vec!["library".into()]
            },
            |s| notices.push(s.to_owned()),
        );
    }
    assert_eq!(checks, 3);
    assert_eq!(notices.len(), 3);
    assert!(notices[0].contains("Display"));
}
