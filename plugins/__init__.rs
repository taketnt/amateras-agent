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
    use super::model_providers::*;
    let profile = match name {
        "anthropic" => anthropic::__init__::profile()?,
        "azure-foundry" => azure_foundry::__init__::profile()?,
        "bedrock" => bedrock::__init__::profile()?,
        "custom" => custom::__init__::profile()?,
        "openai-codex" => openai_codex::__init__::profile()?,
        "openrouter" => openrouter::__init__::profile()?,
        "vertex" => vertex::__init__::profile()?,
        _ => return Err("unknown provider".into()),
    };
    if !choice.allows_import(name, &profile.aliases().collect::<Vec<_>>()) {
        return Err("provider is not enabled".into());
    }
    registry.register_bundled([profile])
}
