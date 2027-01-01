//! Authored reference orchestration. Only the host can resolve approved local references.
use serde_json::{json, Value};
use std::path::{Component, Path};
pub struct ReferenceScope<'a> {
    pub cwd: &'a Path,
    pub own_home: Option<&'a Path>,
    pub context_length: usize,
    pub plugins: bool,
}
impl ReferenceScope<'_> {
    /// The host must pass the resolved (canonical) file path and recheck its identity at open.
    pub fn permits_local_path(&self, canonical: &Path) -> bool {
        canonical.is_absolute()
            && self.cwd.is_absolute()
            && canonical.starts_with(self.cwd)
            && !canonical
                .components()
                .any(|c| matches!(c, Component::ParentDir))
            && self
                .own_home
                .is_none_or(|home| home.is_absolute() && canonical.starts_with(home))
    }
}
pub enum Expansion {
    Unchanged,
    Blocked(Vec<String>),
    Expanded(String),
}
pub trait LocalReferences {
    /// No remote fetching or arbitrary plugins. Return Blocked on an authorization failure.
    fn expand(&self, text: &str, scope: &ReferenceScope<'_>) -> Expansion;
    fn render_chips(&self, text: &str) -> String;
}
pub fn expand_references(
    text: &str,
    scope: &ReferenceScope<'_>,
    resolver: &impl LocalReferences,
) -> Result<String, String> {
    if !text.contains('@') {
        return Ok(text.into());
    }
    if !scope.cwd.is_absolute()
        || scope.context_length == 0
        || scope.own_home.is_some_and(|h| !h.is_absolute())
    {
        return Err("invalid reference scope".into());
    }
    match resolver.expand(text, scope) {
        Expansion::Unchanged => Ok(text.into()),
        Expansion::Expanded(s) => Ok(s),
        Expansion::Blocked(warnings) => {
            let warning = warnings.join("\n");
            Err(if warning.is_empty() {
                "Context reference refused".into()
            } else {
                warning
            })
        }
    }
}
pub struct AuthoredContext {
    pub message: String,
    pub extra: String,
    pub rebound_api_text: Option<String>,
}
pub fn authored_reference_context(
    authored: &str,
    api_text: Option<&str>,
    message: &str,
    scope: &ReferenceScope<'_>,
    resolver: &impl LocalReferences,
) -> Result<AuthoredContext, String> {
    let target = api_text.unwrap_or(authored);
    let mut result = AuthoredContext {
        message: message.into(),
        extra: String::new(),
        rebound_api_text: None,
    };
    if !target.contains('@') {
        return Ok(result);
    }
    let expanded = expand_references(target, scope, resolver)?;
    if api_text.is_some() {
        result.rebound_api_text = Some(expanded.clone())
    }
    if expanded == target {
        return Ok(result);
    }
    let rendered = resolver.render_chips(target);
    if let Some(prefix) = message
        .strip_suffix(authored)
        .filter(|_| !authored.is_empty())
    {
        let label = if api_text.is_some() {
            resolver.render_chips(authored)
        } else {
            rendered.clone()
        };
        result.message = format!("{prefix}{label}");
    }
    result.extra = expanded
        .strip_prefix(rendered.trim_start())
        .unwrap_or(&expanded)
        .into();
    Ok(result)
}
pub fn managed_turn_text(
    row: &Value,
    scope: &ReferenceScope<'_>,
    ignore_user_config: bool,
    resolver: &impl LocalReferences,
) -> Result<Option<String>, String> {
    let Some(text) = row["payload"]["text"].as_str().filter(|s| s.contains('@')) else {
        return Ok(None);
    };
    let restricted = ReferenceScope {
        cwd: scope.cwd,
        own_home: scope.own_home,
        context_length: scope.context_length,
        plugins: scope.plugins && !ignore_user_config,
    };
    expand_references(text, &restricted, resolver).map(Some)
}
pub fn refused_turn_result(row: &Value, refusal: &str) -> Value {
    if row["payload"]["finite"] == true {
        json!({"final_response":"","messages":[],"failed":true,"completed":false,"error":refusal})
    } else {
        json!({"final_response":refusal,"messages":[]})
    }
}

crate::hermes_cli::config::readers! {
    ModelConfig {
        context_length,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        payload || {},
    }
}

crate::native::inputs::required! {
    Row {
        payload,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    ModelConfig {
        context_length,
    }
}
