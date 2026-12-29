use super::agent_init_memory_provider::ProviderWarnings;
use std::path::Path;

pub struct PluginDependencies {
    pub name: String,
    pub key: String,
    pub bundled: bool,
    pub load_failed: bool,
    pub missing: Vec<String>,
    pub checked_environment: Option<Vec<PathBuf>>,
}
use std::path::PathBuf;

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
        if !plugin.missing.is_empty() || plugin.checked_environment.as_deref() != Some(environment)
        {
            plugin.missing = inspect(plugin);
            plugin.checked_environment = Some(environment.to_vec());
        }
        if plugin.missing.is_empty() {
            continue;
        }
        let key = if plugin.key.is_empty() {
            &plugin.name
        } else {
            &plugin.key
        };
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
                "Plugin '{key}' {state}. Missing dependencies: {}",
                plugin.missing.join(", ")
            ),
            &mut say,
        );
    }
}
