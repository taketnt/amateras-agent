//! Display-only runtime metadata, kept separate from the model's response.
use serde_json::Value;
use std::path::Path;
pub struct FooterConfig {
    pub enabled: bool,
    pub fields: Vec<String>,
}
pub fn resolve_footer_config(config: &Value, platform: Option<&str>) -> FooterConfig {
    let display = &config["display"];
    let mut result = FooterConfig {
        enabled: false,
        fields: ["model", "context_pct", "cwd"].map(String::from).into(),
    };
    let local = platform
        .and_then(|p| display["platforms"].get(p))
        .and_then(|c| c.get("runtime_footer"));
    for section in [display.get("runtime_footer"), local].into_iter().flatten() {
        if let Some(enabled) = section["enabled"].as_bool() {
            result.enabled = enabled
        }
        if let Some(fields) = section["fields"].as_array().filter(|a| !a.is_empty()) {
            result.fields = fields
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect();
        }
    }
    result
}
pub fn format_latency(seconds: f64) -> String {
    if seconds < 1.0 {
        return "<1s".into();
    }
    let total = seconds.round_ties_even() as u64;
    if total < 60 {
        format!("{total}s")
    } else {
        format!("{}m{:02}s", total / 60, total % 60)
    }
}
fn short(model: &str) -> &str {
    model.rsplit('/').next().unwrap_or_default()
}
fn home_relative(cwd: &str, home: &Path) -> String {
    if cwd.is_empty() {
        return String::new();
    }
    let path = std::path::absolute(cwd).unwrap_or_else(|_| cwd.into());
    if !home.as_os_str().is_empty() {
        if let Ok(p) = path.strip_prefix(home) {
            if p.as_os_str().is_empty() {
                return "~".into();
            }
            return Path::new("~").join(p).display().to_string();
        }
    }
    path.display().to_string()
}
#[derive(Default)]
pub struct RuntimeFooter<'a> {
    pub model: &'a str,
    pub requested_model: &'a str,
    pub served_model: &'a str,
    pub tokens: i64,
    pub length: i64,
    pub turn_seconds: Option<f64>,
    pub cwd: &'a str,
}
impl RuntimeFooter<'_> {
    pub fn format_runtime_footer(&self, fields: &[String], home: &Path) -> String {
        let requested = if self.requested_model.is_empty() {
            self.model
        } else {
            self.requested_model
        };
        let alias = short(requested);
        fields
            .iter()
            .filter_map(|k| match k.as_str() {
                "model" => Some(short(self.model).to_owned()),
                "served_model"
                    if !self.served_model.is_empty()
                        && self.served_model != requested
                        && self.served_model != alias =>
                {
                    Some(format!("{alias} → {}", self.served_model))
                }
                "context_pct" if self.length > 0 && self.tokens >= 0 => Some(format!(
                    "{}%",
                    (self.tokens as f64 / self.length as f64 * 100.0)
                        .round_ties_even()
                        .clamp(0.0, 100.0)
                )),
                "latency" => self.turn_seconds.filter(|v| *v >= 0.0).map(format_latency),
                "cwd" => Some(home_relative(self.cwd, home)),
                _ => None,
            })
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" · ")
    }
    pub fn build_footer_line(&self, config: &Value, platform: Option<&str>, home: &Path) -> String {
        let cfg = resolve_footer_config(config, platform);
        if cfg.enabled {
            self.format_runtime_footer(&cfg.fields, home)
        } else {
            String::new()
        }
    }
}
pub struct Photo {
    pub url: String,
    pub caption: String,
    pub runtime_footer: Option<String>,
}
pub fn caption_with_footer(
    images: &mut [Photo],
    footer: &str,
    limit: usize,
    animated: impl Fn(&str) -> bool,
) -> bool {
    if footer.is_empty() || limit == 0 {
        return false;
    }
    let Some(image) = images.iter_mut().rev().find(|p| !animated(&p.url)) else {
        return false;
    };
    let caption = if image.caption.is_empty() {
        footer.into()
    } else {
        format!("{}\n\n{footer}", image.caption)
    };
    if caption.encode_utf16().count() > limit {
        return false;
    }
    image.caption = caption;
    image.runtime_footer = Some(footer.into());
    true
}
pub fn caption_landed(result: &Value, images: &[Photo], decode: impl Fn(&str) -> String) -> bool {
    let Some(photo) = images
        .iter()
        .find(|p| p.runtime_footer.as_deref().is_some_and(|s| !s.is_empty()))
    else {
        return false;
    };
    let url = photo.url.as_str();
    let raw = &result["raw_response"];
    if ["deferred", "linked"].iter().any(|k| {
        raw[*k]
            .as_array()
            .is_some_and(|a| a.iter().any(|s| s == url))
    }) {
        return true;
    }
    let path = decode(url.strip_prefix("file://").unwrap_or(url));
    result["success"] == true
        && !raw["failed"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|r| r[0] == url || r[0] == path.as_str())
}
pub fn send_footer_unless_captioned(
    result: &Value,
    images: &[Photo],
    decode: impl Fn(&str) -> String,
    send: impl FnOnce(&str),
) {
    if let Some(footer) = images
        .iter()
        .filter_map(|p| p.runtime_footer.as_deref())
        .find(|f| !f.is_empty())
    {
        if !caption_landed(result, images, decode) {
            send(footer)
        }
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("TERMINAL_CWD", InputType::Text, None)]
};

crate::hermes_cli::config::readers! {
    Cfg {
        platforms,
        runtime_footer,
        enabled,
        fields,
    }
    PlatCfg {
        runtime_footer,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Cfg {
        platforms || {},
    }
    Raw {
        deferred,
        failed,
        linked,
    }
    Section {
        enabled,
        fields,
    }
}

crate::native::inputs::required! {
    RawResponse {
        deferred,
        failed,
        linked,
    }
    Section {
        fields,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Section {
        enabled ["enabled"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        enabled,
        fields,
        runtime_footer,
    }
    PlatCfg {
        runtime_footer,
    }
}

crate::native::inputs::assign! {
    Resolved {
        set_enabled ["enabled"],
        set_fields ["fields"],
    }
}

crate::native::inputs::checks! {
    Cfg {
        has_enabled ["enabled"] truthy,
    }
    Section {
        has_enabled ["enabled"] truthy,
    }
}
