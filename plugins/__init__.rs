//! Registration is explicit and scoped to each client.
pub use super::plugin_loader::{read_plugin_choice, PluginChoice};
pub use super::plugin_storage::{plugin_data_dir, plugin_db};
pub use super::plugin_utils::{lazy_singleton, SingletonSlot};

/// Register only the configured profile. No environmental credential probing.
pub fn register_model_provider(
    registry: &mut crate::providers::Registry,
    name: &str,
    choice: &PluginChoice,
) -> Result<(), String> {
    let profile = bundled_profile(name)?;
    if !choice.allows_import(name, &profile.aliases().collect::<Vec<_>>()) {
        return Err("provider is not enabled".into());
    }
    registry.register_bundled([profile])
}
fn bundled_profile(name: &str) -> Result<crate::providers::ProviderProfile, String> {
    use super::model_providers::*;
    Ok(match name {
        "anthropic" => anthropic::__init__::profile()?,
        "azure-foundry" => azure_foundry::__init__::profile()?,
        "bedrock" => bedrock::__init__::profile()?,
        "custom" => custom::__init__::profile()?,
        "openai-codex" => openai_codex::__init__::profile()?,
        "openrouter" => openrouter::__init__::profile()?,
        "vertex" => vertex::__init__::profile()?,
        _ => return Err("unknown provider".into()),
    })
}
/// Use a single policy snapshot for discovery and registration. No plugin import or probing.
pub fn refresh_model_providers<'a>(
    registries: &'a mut crate::providers::Registries,
    home: &str,
    restricted: bool,
    choice: &PluginChoice,
    custom_names: &[String],
) -> Result<&'a crate::providers::Registry, String> {
    registries.refresh(home, restricted, |registry| {
        let mut profiles = Vec::new();
        for name in crate::providers::ADOPTED_PROVIDERS {
            let profile = bundled_profile(name)?;
            let aliases = profile.aliases().collect::<Vec<_>>();
            if choice.allows_import(name, &aliases) {
                profiles.push(profile)
            }
        }
        registry.register_bundled(profiles)?;
        registry.set_named_custom(custom_names.iter().cloned());
        Ok(())
    })
}
