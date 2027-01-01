//! OpenRouter catalog metadata supplied by the owner. No network or inference.
use serde_json::{json, Value};
use std::collections::BTreeSet;

pub fn parse_openrouter_reasoning_capabilities(item: &Value) -> Option<Value> {
    let params = item["supported_parameters"].as_array()?;
    if !params.iter().any(|p| p == "reasoning") {
        return Some(json!({"supports_reasoning":false}));
    }
    let info = &item["reasoning"];
    let efforts = info["supported_efforts"].as_array().map(|values| {
        let mut seen = BTreeSet::new();
        values
            .iter()
            .filter_map(Value::as_str)
            .map(|s| s.trim().to_lowercase())
            .filter(|s| !s.is_empty() && seen.insert(s.clone()))
            .collect::<Vec<_>>()
    });
    Some(json!({
        "supports_reasoning":true,
        "supported_efforts":efforts,
        "mandatory":info["mandatory"] == true
    }))
}

pub fn seed_reasoning_caps(items: &Value) -> Option<Value> {
    let mut result = serde_json::Map::new();
    for item in items.as_array()? {
        let Some(id) = item["id"].as_str().map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        let mut caps = parse_openrouter_reasoning_capabilities(item).unwrap_or_default();
        if let Some(inputs) = item["architecture"]["input_modalities"].as_array() {
            for (kind, field) in [
                ("image", "supports_vision"),
                ("audio", "supports_audio"),
                ("video", "supports_video"),
            ] {
                caps[field] = json!(inputs.iter().any(|v| v == kind));
            }
        }
        result.insert(id.to_owned(), caps);
    }
    (!result.is_empty()).then_some(Value::Object(result))
}

pub const DISK_TTL_SECONDS: u64 = 24 * 3600;

pub fn load_reasoning_caps_disk<'a>(
    data: &'a Value,
    url: &str,
    now: f64,
) -> Option<(&'a Value, f64)> {
    let entry = data.get(url)?;
    let caps = entry.get("caps")?;
    if caps.as_object()?.is_empty() {
        return None;
    }
    let ts = entry["ts"]
        .as_f64()
        .or_else(|| entry["ts"].as_str()?.parse::<f64>().ok());
    let age = ts
        .filter(|ts| ts.is_finite())
        .map_or(DISK_TTL_SECONDS as f64, |ts| (now - ts).max(0.0));
    Some((caps, age))
}

pub fn openrouter_model_reasoning_capabilities<'a>(
    caps: &'a Value,
    model: &str,
) -> Option<&'a Value> {
    let model = model.trim();
    if model.is_empty() {
        return None;
    }
    caps.get(model)
        .filter(|v| v["supports_reasoning"].is_boolean())
}

crate::native::inputs::fields! {
    Payload {
        data,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        caps,
        ts || 0,
    }
    Item {
        architecture,
        id || "",
        reasoning,
        supported_parameters,
    }
}

pub const REASONING_CAPS_DISK_TTL_SECONDS: usize = 24 * 3600;

crate::native::inputs::selectors! {
    @module membership;
    Caps {
        supports_reasoning ["supports_reasoning"],
        supports_video ["supports_video"],
    }
    Params {
        reasoning ["reasoning"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Arch {
        input_modalities,
    }
    Reasoning {
        mandatory,
        supported_efforts,
    }
    Src {
        cache,
        disk_checked,
        failed_at,
        vision_refreshed,
        warm_started,
    }
}

crate::native::inputs::checks! {
    Reasoning {
        mandatory_is_true ["mandatory"] eq => true,
    }
    Src {
        cache_is_null ["cache"] eq => null,
        has_disk_checked ["disk_checked"] truthy,
        has_vision_refreshed ["vision_refreshed"] truthy,
        has_warm_started ["warm_started"] truthy,
    }
}

crate::native::inputs::normalized! {
    Item {
        id_strip ["id"] trim true true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_is_distinct_from_unsupported() {
        let caps = seed_reasoning_caps(&json!([
            {"id":"a","architecture":{"input_modalities":["image"]}},
            {"id":"b","supported_parameters":[]},
            {"id":"c","supported_parameters":["reasoning"],"reasoning":{"mandatory":true,"supported_efforts":[" High ","HIGH","low"]}}
        ])).unwrap();
        assert!(openrouter_model_reasoning_capabilities(&caps, "a").is_none());
        assert_eq!(caps["a"]["supports_vision"], true);
        assert_eq!(caps["a"]["supports_audio"], false);
        assert_eq!(
            openrouter_model_reasoning_capabilities(&caps, "b").unwrap()["supports_reasoning"],
            false
        );
        assert_eq!(caps["c"]["supported_efforts"], json!(["high", "low"]));
        assert_eq!(caps["c"]["mandatory"], true);
    }

    #[test]
    fn cache_is_endpoint_scoped_and_preserves_stale_entries() {
        let doc = json!({"one":{"caps":{"m":null},"ts":10}});
        assert!(load_reasoning_caps_disk(&doc, "two", 12.0).is_none());
        assert_eq!(load_reasoning_caps_disk(&doc, "one", 5.0).unwrap().1, 0.0);
        assert_eq!(
            load_reasoning_caps_disk(&doc, "one", 90010.0).unwrap().1,
            90000.0
        );
    }
}
