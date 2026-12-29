use serde_json::{json, Value};
use std::collections::BTreeMap;
pub trait Plugin {
    fn available(&self) -> bool;
    fn voice_compatible(&self) -> bool;
    fn stream_sample_rate(&self) -> Option<f64>;
    fn synthesize(
        &self,
        text: &str,
        output: &str,
        format: &str,
        voice: &Value,
    ) -> Result<Option<String>, String>;
}
#[derive(Default)]
pub struct Plugins<'a>(BTreeMap<String, &'a dyn Plugin>);
pub fn plugin_route_key(name: &str, cfg: &Value) -> Option<String> {
    let key = name.trim().to_ascii_lowercase();
    if key.is_empty()
        || matches!(
            key.as_str(),
            "nous"
                | "openai"
                | "edge"
                | "neutts"
                | "piper"
                | "kittentts"
                | "elevenlabs"
                | "xai"
                | "gemini"
                | "mistral"
                | "minimax"
                | "deepinfra"
                | "command"
        )
        || cfg[&key].get("command").is_some()
        || cfg["providers"][&key].get("command").is_some()
    {
        return None;
    }
    Some(key)
}
pub fn plugin_voice_kwargs(cfg: &Value) -> Value {
    json!({"voice":cfg["voice"].as_str().filter(|v|!v.is_empty()),"model":cfg["model"].as_str().filter(|v|!v.is_empty()),"speed":cfg["speed"].as_f64()})
}
impl<'a> Plugins<'a> {
    pub fn register(&mut self, name: &str, plugin: &'a dyn Plugin) -> bool {
        let Some(key) = plugin_route_key(name, &Value::Null) else {
            return false;
        };
        self.0.insert(key, plugin);
        true
    }
    pub fn lookup(&self, name: &str, cfg: &Value) -> Option<&'a dyn Plugin> {
        self.0.get(&plugin_route_key(name, cfg)?).copied()
    }
    pub fn pcm_streaming_provider(&self, name: &str, cfg: &Value) -> Option<(&'a dyn Plugin, u32)> {
        let p = self.lookup(name, cfg).filter(|p| p.available())?;
        let rate = p
            .stream_sample_rate()
            .filter(|v| v.is_finite() && *v >= 1.0 && *v <= u32::MAX as f64)?;
        Some((p, rate as u32))
    }
    pub fn dispatch(
        &self,
        name: &str,
        cfg: &Value,
        text: &str,
        output: &str,
        authorize: impl FnOnce(&str, &str, &str) -> bool,
    ) -> Result<Option<String>, String> {
        let Some(key) = plugin_route_key(name, cfg) else {
            return Ok(None);
        };
        let Some(plugin) = self.0.get(&key) else {
            return Ok(None);
        };
        if !authorize(&key, text, output) {
            return Err("speech operation denied".into());
        }
        let fmt = crate::agent::tts_provider::resolve_output_format(cfg["output_format"].as_str());
        let written = plugin.synthesize(text, output, fmt, &plugin_voice_kwargs(cfg))?;
        Ok(Some(
            written
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| output.into()),
        ))
    }
}

use crate::agent::{
    tts_provider::{Options, TtsProvider},
    tts_registry::registry,
};
use std::{path::Path, sync::Arc};
impl Plugin for Arc<dyn TtsProvider> {
    fn available(&self) -> bool {
        self.as_ref().is_available()
    }
    fn voice_compatible(&self) -> bool {
        self.as_ref().voice_compatible()
    }
    fn stream_sample_rate(&self) -> Option<f64> {
        if !self.as_ref().streams_pcm() {
            return None;
        }
        self.as_ref().stream_sample_rate().map(f64::from)
    }
    fn synthesize(
        &self,
        text: &str,
        output: &str,
        format: &str,
        voice: &Value,
    ) -> Result<Option<String>, String> {
        let options = Options {
            voice: voice["voice"].as_str(),
            model: voice["model"].as_str(),
            speed: voice["speed"].as_f64(),
            format: Some(format),
            ..Options::default()
        };
        self.as_ref()
            .synthesize(text, Path::new(output), &options)
            .map(Some)
    }
}
/// Pin the chosen instance before asking for permission. Never hold a registry lock while calling host code.
pub fn dispatch_registered(
    home: &Path,
    name: &str,
    cfg: &Value,
    text: &str,
    output: &str,
    authorize: impl FnOnce(&str, &str, &str) -> bool,
) -> Result<Option<String>, String> {
    let Some(key) = plugin_route_key(name, cfg) else {
        return Ok(None);
    };
    let provider = registry()
        .read()
        .map_err(|_| "TTS registry unavailable")?
        .get_provider(&key, home);
    let Some(provider) = provider else {
        return Ok(None);
    };
    let mut plugins = Plugins::default();
    plugins.register(&key, &provider);
    plugins.dispatch(&key, cfg, text, output, authorize)
}
