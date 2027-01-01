//! Resolve image capability from a local configuration and an optional
//! catalog snapshot. No network probe is made during request construction.
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageMode {
    Native,
    Text,
}

pub fn capability_flag(value: &Value) -> Option<bool> {
    match value {
        Value::Bool(flag) => Some(*flag),
        Value::Number(n) => match n.as_u64() {
            Some(0) => Some(false),
            Some(1) => Some(true),
            _ => None,
        },
        Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
            "true" | "yes" | "on" | "1" => Some(true),
            "false" | "no" | "off" | "0" => Some(false),
            _ => None,
        },
        _ => None,
    }
}
fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default().trim()
}

pub fn supports_vision_override(
    config: &Value,
    provider: &str,
    model: &str,
    requested: &str,
) -> Option<bool> {
    if let Some(flag) = capability_flag(&config["model"]["supports_vision"]) {
        return Some(flag);
    }
    let mut names = Vec::new();
    for name in [
        requested.trim(),
        provider.trim(),
        text(&config["model"]["provider"]),
    ] {
        for candidate in [Some(name), name.strip_prefix("custom:")]
            .into_iter()
            .flatten()
        {
            if !candidate.is_empty() && !names.contains(&candidate) {
                names.push(candidate);
            }
        }
    }
    let lookup = |p: &Value| {
        let entry = &p["models"][model.trim()];
        capability_flag(entry.get("supports_vision").unwrap_or(&entry["vision"]))
    };
    for name in &names {
        if let Some(flag) = lookup(&config["providers"][*name]) {
            return Some(flag);
        }
    }
    for name in names {
        for entry in config["custom_providers"].as_array().into_iter().flatten() {
            if name.eq_ignore_ascii_case(text(&entry["name"])) {
                if let Some(flag) = lookup(entry) {
                    return Some(flag);
                }
            }
        }
    }
    None
}

pub fn decide_image_input_mode(options: &Value) -> ImageMode {
    let config = &options["config"];
    match text(&config["agent"]["image_input_mode"])
        .to_ascii_lowercase()
        .as_str()
    {
        "native" => return ImageMode::Native,
        "text" => return ImageMode::Text,
        _ => {}
    }
    let aux = &config["auxiliary"]["vision"];
    let provider = text(&aux["provider"]);
    if (!provider.is_empty() && !provider.eq_ignore_ascii_case("auto"))
        || !text(&aux["model"]).is_empty()
        || !text(&aux["base_url"]).is_empty()
    {
        return ImageMode::Text;
    }
    let support = supports_vision_override(
        config,
        text(&options["provider"]),
        text(&options["model"]),
        text(&options["requested_provider"]),
    )
    .or_else(|| capability_flag(&options["supports_vision"]))
    .or_else(|| capability_flag(&options["profile"]["supports_vision"]));
    if support == Some(true) {
        ImageMode::Native
    } else {
        ImageMode::Text
    }
}

crate::hermes_cli::config::readers! {
    Cfg {
        custom_providers,
        model,
        providers,
    }
    ModelCfg {
        provider,
    }
}

pub const ORDERED_IMAGE_EXTS: &[&str] = &[
    ".png", ".jpg", ".jpeg", ".gif", ".webp", ".bmp", ".tiff", ".tif", ".heic",
];

pub fn matches_universally_supported_mimes(value: &str) -> bool {
    matches!(
        value,
        "image/png" | "image/jpeg" | "image/gif" | "image/webp"
    )
}

pub fn matches_default_captions(value: &str) -> bool {
    matches!(
        value,
        "What do you see in this image?" | "What's in this attachment?"
    )
}

pub fn lookup_suffix_mimes(key: &str) -> Option<&'static str> {
    match key {
        ".jpg" | ".jpeg" => Some("image/jpeg"),
        ".png" => Some("image/png"),
        ".gif" => Some("image/gif"),
        ".webp" => Some("image/webp"),
        ".bmp" => Some("image/bmp"),
        _ => None,
    }
}

crate::native::patterns::compiled!(
    IMAGE_NOTE_PATTERN,
    r#"\A(?:\[The user (?:sent|attached) an image[\s\S]*?image_url: ([^\n]+?)(?: ~)?\](?:\n\n|$))"#
);

crate::native::patterns::compiled!(
    NATIVE_HINTS_PATTERN,
    r#"\n\n((?:\[(?:Image|Audio|Video) attached(?: at)?: [^\n]+\]\n?)+)$"#
);

crate::native::patterns::compiled!(
    NATIVE_HINT_PATTERN,
    r#"\[Image attached(?: at)?: ([^\n]+)\]"#
);

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        models,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Cfg {
        model_overrides ["model_overrides"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        custom_providers,
        model,
        providers,
    }
    ModelCfg {
        provider,
    }
    Owner {
        base_url,
        name,
    }
    Vision {
        base_url,
        model,
        provider,
    }
}

crate::native::inputs::assign! {
    Extra {
        set_config ["config"],
        set_override_provider ["override_provider"],
    }
}

crate::native::inputs::normalized! {
    Vision {
        provider_lower ["provider"] lower false false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn strict_flags() {
        for v in [
            json!(" YES "),
            json!(true),
            json!(1),
            json!("On"),
            json!("1"),
        ] {
            assert_eq!(capability_flag(&v), Some(true));
        }
        for v in [
            json!(" false "),
            json!(false),
            json!(0),
            json!("off"),
            json!("NO"),
        ] {
            assert_eq!(capability_flag(&v), Some(false));
        }
        for v in [
            json!(null),
            json!(1.0),
            json!(2),
            json!("enabled"),
            json!([]),
        ] {
            assert_eq!(capability_flag(&v), None);
        }
    }
    #[test]
    fn live_name_then_runtime_then_persisted_name() {
        let mut c = json!({"model":{"provider":"old"},"providers":{"old":{"models":{"m":{"vision":false}}},"custom":{"models":{"m":{"supports_vision":true}}},"alias":{"models":{"m":{"vision":"false"}}}}});
        let check = |v: &Value| supports_vision_override(v, "custom", " m ", "custom:alias");
        assert_eq!(check(&c), Some(false));
        c["providers"]["alias"] = Value::Null;
        assert_eq!(check(&c), Some(true));
        c["providers"]["custom"] = Value::Null;
        assert_eq!(check(&c), Some(false));
        c["model"]["supports_vision"] = json!("true");
        assert_eq!(check(&c), Some(true));
    }
    #[test]
    fn legacy_list_respects_name_priority_and_standard_mapping_wins() {
        let mut c = json!({"custom_providers":[{"name":"custom","models":{"m":{"vision":false}}},{"name":"ALIAS","models":{"m":{"vision":true}}}]});
        assert_eq!(
            supports_vision_override(&c, "custom", "m", "custom:alias"),
            Some(true)
        );
        c["providers"] = json!({"custom":{"models":{"m":{"vision":false}}}});
        assert_eq!(
            supports_vision_override(&c, "custom", "m", "custom:alias"),
            Some(false)
        );
    }
    #[test]
    fn explicit_mode_precedes_auxiliary_and_capability() {
        use ImageMode::*;
        let mut o = json!({"supports_vision":true,"config":{"agent":{"image_input_mode":"invalid"},"auxiliary":{"vision":{"provider":" Auto "}}}});
        assert_eq!(decide_image_input_mode(&o), Native);
        for key in ["model", "base_url", "provider"] {
            let mut configured = o.clone();
            configured["config"]["auxiliary"]["vision"][key] = json!("explicit");
            assert_eq!(decide_image_input_mode(&configured), Text);
            configured["config"]["agent"]["image_input_mode"] = json!(" Native ");
            assert_eq!(decide_image_input_mode(&configured), Native);
        }
        o["config"]["agent"]["image_input_mode"] = json!("text");
        assert_eq!(decide_image_input_mode(&o), Text);
        assert_eq!(decide_image_input_mode(&Value::Null), Text);
    }
}
