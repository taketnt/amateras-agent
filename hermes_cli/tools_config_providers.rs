//! Offline provider readiness. Hosts supply presence, never credential values.
use super::{tools_config::provider_env_ready, tools_config_post_setup::Installed};
use crate::tools::tool_backend_helpers::read_web_capability_selection;
use serde_json::{json, Value};
use std::collections::BTreeSet;

pub fn web_provider_capabilities(backend: &str) -> &'static [&'static str] {
    if backend.trim().eq_ignore_ascii_case("exa") {
        &["search", "extract"]
    } else {
        &[]
    }
}

pub fn web_serving_backends(config: &Value) -> BTreeSet<String> {
    ["search", "extract"]
        .into_iter()
        .filter_map(|cap| read_web_capability_selection(config, cap).ok().flatten())
        .collect()
}

pub fn select_web_provider(config: &Value, backend: &str) -> Result<Value, &'static str> {
    if !config.is_object() || web_provider_capabilities(backend).is_empty() {
        return Err("Unsupported web provider");
    }
    let mut next = config.clone();
    if next.get("web").is_none() {
        next["web"] = json!({});
    }
    let web = next["web"].as_object_mut().ok_or("Invalid web settings")?;
    for key in ["use_gateway", "search_backend", "extract_backend"] {
        web.remove(key);
    }
    web.insert("backend".into(), json!("exa"));
    if let Some(tiers) = web.get_mut("provider_tier").and_then(Value::as_object_mut) {
        tiers.remove("exa");
    }
    Ok(next)
}

pub fn provider_readiness_status(
    row: &Value,
    config: &Value,
    installed: &Installed,
    platform: &str,
    present: impl Fn(&str) -> bool,
) -> &'static str {
    if !row.is_object() {
        return "unavailable";
    }
    if let Some(backend) = row.get("web_backend") {
        if web_provider_capabilities(backend.as_str().unwrap_or_default()).is_empty() {
            return "unavailable";
        }
        if !present(crate::plugins::web::exa::provider::ExaWebSearchProvider::KEY_ENV) {
            return "needs_keys";
        }
    }
    if !provider_env_ready(row, present) {
        return "needs_keys";
    }
    if let Some(key) = row["post_setup"].as_str() {
        if !installed.ready(key, platform, config) {
            return if key == "openai_codex" {
                "needs_auth"
            } else {
                "needs_setup"
            };
        }
    }
    "ready"
}

crate::hermes_cli::config::readers! {
    Config {
        web,
        browser_cloud_provider ["browser", "cloud_provider"],
        browser_engine ["browser", "engine"],
        image_gen => {},
    }
    WebCfg {
        provider_tier,
        use_gateway,
    }
    GenCfg {
        provider,
        use_gateway,
    }
    ImageCfg {
        provider,
        use_gateway,
    }
    C {
        computer_use_backend ["computer_use", "backend"],
        x_search_provider ["x_search", "provider"],
    }
    CurCfg {
        model,
        provider,
    }
    VisionCfg {
        provider,
        model,
        base_url,
    }
}

pub fn lookup_provider_marker_sections(key: &str) -> Option<&'static str> {
    match key {
        "tts_provider" => Some("tts"),
        "stt_provider" => Some("stt"),
        "x_search_provider" => Some("x_search"),
        "browser_provider" => Some("browser"),
        "web_backend" => Some("web"),
        "image_gen_plugin_name" | "imagegen_backend" => Some("image_gen"),
        "video_gen_plugin_name" => Some("video_gen"),
        _ => None,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        badge => "",
        env_vars => [],
        post_setup,
        tag => "",
        web_tier,
    }
    Row {
        env_vars,
        web_backend,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Meta {
        price => "",
        speed => "",
        strengths => "",
    }
    Provider {
        browser_engine,
        computer_use_backend,
        image_gen_plugin_name,
        imagegen_backend,
        post_setup,
        stt_provider,
        tts_provider,
        video_gen_plugin_name,
        web_backend,
        web_search_plugin_name,
        web_tier,
        x_search_provider,
    }
    Schema {
        variants || [],
    }
    VisionCfg {
        base_url || "",
        model || "",
        provider || "",
    }
}

crate::native::inputs::required! {
    Backend {
        catalog_fn,
        config_key,
        display,
    }
    Cat {
        name,
        setup_note,
    }
    Cfg {
        provider,
    }
    Entry {
        post_setup,
        web_tier,
    }
    Provider {
        browser_engine,
        browser_provider,
        computer_use_backend,
        imagegen_backend,
        name,
        post_setup,
        stt_provider,
        tts_provider,
        web_backend,
        web_tier,
        x_search_provider,
    }
    Var {
        key,
    }
    Widths {
        model,
        speed,
        strengths,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Provider {
        browser_provider ["browser_provider"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cat {
        icon => "",
        name,
        providers => [],
        setup_note,
        setup_title => "Choose a provider",
    }
    Chosen {
        models => [],
        name,
        slug,
    }
    Config {
        image_gen => {},
        web,
    }
    CurCfg {
        model,
        provider,
    }
    GenCfg {
        provider,
        use_gateway,
    }
    ImageCfg {
        provider,
        use_gateway,
    }
    Var {
        default_field ["default"] => "",
        url => "",
    }
    WebCfg {
        provider_tier,
        use_gateway,
    }
}

crate::native::inputs::edits! {
    Cfg {
        pop_use_gateway remove ["use_gateway"] => null,
    }
    Config {
        setdefault_browser insert ["browser"] => {},
        setdefault_computer_use insert ["computer_use"] => {},
    }
    Section {
        pop_use_gateway remove ["use_gateway"] => null,
    }
    VisionCfg {
        pop_base_url remove ["base_url"] => null,
        pop_model remove ["model"] => null,
    }
    WebCfg {
        pop_extract_backend remove ["extract_backend"] => null,
        pop_search_backend remove ["search_backend"] => null,
        setdefault_provider_tier insert ["provider_tier"] => {},
    }
}

crate::native::inputs::assign! {
    CurCfg {
        set_model ["model"],
    }
    Row {
        set_post_setup ["post_setup"],
        set_web_tier ["web_tier"],
    }
    Section {
        set_provider ["provider"],
    }
    StorageCfg {
        set_enabled ["enabled"],
        set_expires_after ["expires_after"],
        set_public_url ["public_url"] => true,
    }
    VisionCfg {
        set_base_url ["base_url"],
        set_model ["model"],
        set_provider ["provider"],
    }
}

crate::native::inputs::checks! {
    Entry {
        has_post_setup ["post_setup"] truthy,
    }
    GenCfg {
        use_gateway_is_not_null ["use_gateway"] ne => null,
    }
    Provider {
        has_browser_engine ["browser_engine"] truthy,
        has_computer_use_backend ["computer_use_backend"] truthy,
        has_env_vars ["env_vars"] truthy,
        has_post_setup ["post_setup"] truthy,
        has_stt_provider ["stt_provider"] truthy,
        has_web_backend ["web_backend"] truthy,
        has_x_search_provider ["x_search_provider"] truthy,
    }
}

crate::native::inputs::normalized! {
    VisionCfg {
        base_url_strip ["base_url"] trim true true => "",
        model_strip ["model"] trim true true => "",
        provider_strip ["provider"] trim true true => "",
    }
}

pub(crate) fn config_changes(before: &Value, after: &Value) -> Value {
    fn walk(old: &Value, new: &Value, prefix: &str, out: &mut Value) {
        let keys = old
            .as_object()
            .into_iter()
            .chain(new.as_object())
            .flat_map(|o| o.keys())
            .collect::<BTreeSet<_>>();
        for key in keys {
            let path = format!("{prefix}{key}");
            let (a, b) = (&old[key], &new[key]);
            if a == b {
                continue;
            }
            if (a.is_object() && b.is_null()) || (b.is_object() && (a.is_null() || a.is_object())) {
                walk(a, b, &format!("{path}."), out)
            } else {
                out[path] = b.clone()
            }
        }
    }
    let mut out = json!({});
    walk(before, after, "", &mut out);
    out
}

pub(crate) fn provider_key<'a>(group: &str, row: &'a Value) -> Option<(&'static str, &'a str)> {
    let (key, marker) = match group {
        "browser" if row.get("browser_engine").is_some() => ("engine", "browser_engine"),
        "browser" => ("cloud_provider", "browser_provider"),
        "web" => ("backend", "web_backend"),
        "tts" => ("provider", "tts_provider"),
        "stt" => ("provider", "stt_provider"),
        "x_search" => ("provider", "x_search_provider"),
        "computer_use" => ("backend", "computer_use_backend"),
        "image_gen" if row.get("image_gen_plugin_name").is_none() => {
            ("provider", "imagegen_backend")
        }
        "image_gen" => ("provider", "image_gen_plugin_name"),
        "video_gen" => ("provider", "video_gen_plugin_name"),
        _ => return None,
    };
    row[marker]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| (key, s))
}
pub fn active_selection(config: &Value, group: &str, row: &Value) -> bool {
    let Some((key, expected)) = provider_key(group, row) else {
        return false;
    };
    if group == "web" {
        return web_serving_backends(config).contains(expected);
    }
    config[group][key]
        .as_str()
        .is_some_and(|s| s.trim().eq_ignore_ascii_case(expected))
}
pub fn provider_selection(
    config: &Value,
    group: &str,
    row: &Value,
    capability: Option<&str>,
) -> Result<Value, &'static str> {
    if !config.is_object()
        || !row["managed_nous_feature"].is_null()
        || row["requires_nous_auth"] == true
    {
        return Err("unsupported provider");
    }
    let (key, value) = provider_key(group, row).ok_or("unsupported provider")?;
    let mut next = config.clone();
    if !next[group].is_null() && !next[group].is_object() {
        return Err("invalid provider settings");
    }
    if let Some(cap) = capability {
        if group != "web" || !web_provider_capabilities(value).contains(&cap) {
            return Err("unsupported capability");
        }
        next[group][format!("{cap}_backend")] = value.into();
        if let Some(tiers) = next[group]["provider_tier"].as_object_mut() {
            tiers.remove(value);
        }
    } else if group == "web" {
        return select_web_provider(config, value);
    } else {
        next[group][key] = value.into();
        if let Some(obj) = next[group].as_object_mut() {
            obj.remove("use_gateway");
        }
    }
    Ok(next)
}
pub fn provider_selection_keys(config: &Value, group: &str, rows: &[Value]) -> BTreeSet<String> {
    let mut keys = BTreeSet::new();
    for row in rows {
        for base in [config, &json!({})] {
            if let Ok(next) = provider_selection(base, group, row, None) {
                if let Some(changes) = config_changes(base, &next).as_object() {
                    keys.extend(changes.keys().cloned())
                }
            }
        }
    }
    keys
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_web_choice_replaces_both_old_overrides() {
        let old = json!({"web":{"use_gateway":true,"search_backend":"other","extract_backend":"other","limit":5}});
        let next = select_web_provider(&old, "Exa").unwrap();
        assert_eq!(next["web"], json!({"backend":"exa","limit":5}));
        assert_eq!(
            web_serving_backends(&next),
            BTreeSet::from(["exa".to_owned()])
        );
        assert!(select_web_provider(&old, "other").is_err());
    }

    #[test]
    fn readiness_is_not_implied_by_selection() {
        let row = json!({"web_backend":"exa"});
        let cfg = json!({"web":{"backend":"exa"}});
        let check =
            |key| provider_readiness_status(&row, &cfg, &Installed::default(), "linux", |_| key);
        assert_eq!(check(false), "needs_keys");
        assert_eq!(check(true), "ready");
    }
}
