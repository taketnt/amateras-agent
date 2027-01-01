//! Explicit selections only. No credential readers or implicit backend discovery.
use crate::utils::booleans::parse_bool;
pub fn matches_valid_modal_modes(value: &str) -> bool {
    matches!(value, "auto" | "direct" | "managed")
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        base_url || "",
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Raw {
        use_gateway,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Entry {
        key_env,
    }
}

crate::native::inputs::normalized! {
    Entry {
        base_url_strip ["base_url"] trim true true => "",
    }
}

#[cfg(test)]
use serde_json::json;
use serde_json::Value;
use std::collections::BTreeSet;

pub fn normalize_browser_cloud_provider(value: Option<&str>) -> String {
    value
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .unwrap_or("local")
        .to_ascii_lowercase()
}
fn keys(section: &str) -> &'static [&'static str] {
    match section {
        "browser" => &["cloud_provider"],
        "web" => &["backend"],
        _ => &["provider", "backend", "cloud_provider"],
    }
}
pub fn selection_config_keys() -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for section in ["browser", "web", "image_gen", "video_gen", "tts", "stt"] {
        for key in keys(section).iter().copied().chain(["use_gateway"]) {
            out.insert(format!("{section}.{key}"));
        }
    }
    out.extend(["web.search_backend".into(), "web.extract_backend".into()]);
    out
}
fn picked(v: &Value) -> Option<String> {
    v.as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase)
}
pub fn selection_exists(cfg: &Value, section: &str) -> bool {
    let block = &cfg[section];
    parse_bool(&block["use_gateway"], false)
        || keys(section).iter().any(|k| picked(&block[*k]).is_some())
        || section == "web"
            && ["search_backend", "extract_backend"]
                .iter()
                .any(|k| picked(&block[*k]).is_some())
}
fn checked(
    section: &str,
    choice: Option<String>,
    allowed: &[&str],
) -> Result<Option<String>, &'static str> {
    if let Some(s) = choice.as_deref() {
        if matches!(s, "nous" | "managed")
            || !allowed.contains(&s)
            || section == "web" && s != "exa"
        {
            return Err("backend unavailable");
        }
    }
    Ok(choice)
}
pub fn read_selection(
    cfg: &Value,
    section: &str,
    allowed: &[&str],
) -> Result<Option<String>, &'static str> {
    let block = &cfg[section];
    if parse_bool(&block["use_gateway"], false) {
        return Err("managed gateway unavailable");
    }
    checked(
        section,
        keys(section).iter().find_map(|k| picked(&block[*k])),
        allowed,
    )
}
pub fn read_web_capability_selection(
    cfg: &Value,
    capability: &str,
) -> Result<Option<String>, &'static str> {
    if !matches!(capability, "search" | "extract") {
        return Err("unknown capability");
    }
    if let Some(choice) = picked(&cfg["web"][format!("{capability}_backend")]) {
        return checked("web", Some(choice), &["exa"]);
    }
    read_selection(cfg, "web", &["exa"])
}
pub fn selection_error(section: &str, selection: &str, failure: &str) -> String {
    format!("{section} is configured to use {selection}, but {failure}. Check the Amateras tools configuration.")
}
#[test]
fn selected_web_only() {
    let cfg = json!({"web":{"backend":"unsupported","search_backend":"Exa"}});
    assert_eq!(
        read_web_capability_selection(&cfg, "search")
            .unwrap()
            .as_deref(),
        Some("exa")
    );
    assert!(read_web_capability_selection(&cfg, "extract").is_err());
    assert!(read_selection(&json!({"web":{"use_gateway":true}}), "web", &["exa"]).is_err());
}
