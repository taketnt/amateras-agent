//! Registration is explicit and scoped to each client.
pub use super::plugin_loader::{read_plugin_choice,PluginChoice};
pub use super::plugin_storage::{plugin_data_dir,plugin_db};
pub use super::plugin_utils::{lazy_singleton,SingletonSlot};

/// Register only the configured profile. No environmental credential probing.
pub fn register_model_provider(registry:&mut crate::providers::Registry,name:&str,choice:&PluginChoice)->Result<(),String>{
 use super::model_providers::*;
 if !choice.allows_import(name,&[]){return Err("provider is not enabled".into())}
 match name{
 "anthropic"=>anthropic::__init__::register(registry),
 "azure-foundry"=>azure_foundry::__init__::register(registry),
 "bedrock"=>bedrock::__init__::register(registry),
 "custom"=>custom::__init__::register(registry),
 "openai-codex"=>openai_codex::__init__::register(registry),
 "openrouter"=>openrouter::__init__::register(registry),
 "vertex"=>vertex::__init__::register(registry),
 _=>Err("unknown provider".into())
 }
}
