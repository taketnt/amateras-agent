//! Filter image and video generation-only models from parsed chat catalogs.
use serde_json::Value;
use std::{
    collections::HashSet,
    sync::{LazyLock, RwLock},
};

static SEEN: LazyLock<RwLock<HashSet<String>>> = LazyLock::new(RwLock::default);

pub fn note_generation_model(model_id: &str) {
    let key = model_id.trim().to_lowercase();
    if !key.is_empty() {
        SEEN.write().unwrap_or_else(|e| e.into_inner()).insert(key);
    }
}

pub fn model_id_is_generation(model_id: &str) -> bool {
    let key = model_id.trim().to_ascii_lowercase();
    let separator = |c: char| matches!(c, '/' | '_' | '.' | '-');
    // "image" and "video" are already separator-bounded tokens in text-to-image
    // and video-generation. Only stable-diffusion requires a literal hyphen.
    key.split(separator)
        .any(|s| matches!(s, "image" | "video" | "sdxl" | "flux"))
        || key.match_indices("stable-diffusion").any(|(i, token)| {
            key[..i].chars().next_back().is_none_or(separator)
                && key[i + token.len()..].chars().next().is_none_or(separator)
        })
}

fn generation_type(value: &Value) -> bool {
    matches!(
        value
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase()
            .as_str(),
        "image"
            | "image_generation"
            | "image-generation"
            | "image-gen"
            | "video"
            | "video_generation"
            | "video-generation"
            | "video-gen"
    )
}

fn tagged(value: &Value) -> bool {
    value
        .as_array()
        .is_some_and(|tags| tags.iter().any(generation_type))
}

pub fn catalog_item_is_generation(item: &Value) -> bool {
    if !item.is_object() {
        return false;
    }
    let caps = &item["capabilities"];
    if item["id"].as_str().is_some_and(model_id_is_generation)
        || generation_type(&item["type"])
        || generation_type(&caps["type"])
        || tagged(&item["tags"])
        || tagged(&caps["tags"])
        || tagged(&item["metadata"]["tags"])
    {
        return true;
    }
    let mut generation = false;
    for output in item["architecture"]["output_modalities"]
        .as_array()
        .into_iter()
        .flatten()
    {
        match output
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "text" | "chat" => return false,
            "image" | "video" => generation = true,
            _ => (),
        }
    }
    generation
}

pub fn note_catalog_item(item: &Value) -> bool {
    if !catalog_item_is_generation(item) {
        return false;
    }
    if let Some(id) = item["id"].as_str() {
        note_generation_model(id);
    }
    true
}

pub fn is_known_non_chat_model(model_id: &str) -> bool {
    model_id_is_generation(model_id)
        || SEEN
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .contains(&model_id.trim().to_lowercase())
}

pub fn without_generation_models(mut models: Vec<String>) -> Vec<String> {
    models.retain(|mid| !is_known_non_chat_model(mid));
    models
}

pub fn chat_catalog_ids(items: &Value) -> Vec<String> {
    items
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let id = item.get("id")?.as_str()?;
            (!note_catalog_item(item)).then(|| id.to_owned())
        })
        .collect()
}

crate::native::inputs::fields! {
    Metadata {
        tags,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Item {
        architecture,
        capabilities,
        id,
        metadata,
        tags,
        type_field ["type"],
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Capabilities {
        tags,
        type_field ["type"] || "",
    }
}

crate::native::inputs::required! {
    Item {
        id,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Item {
        id ["id"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Architecture {
        output_modalities,
    }
}

crate::native::inputs::normalized! {
    Capabilities {
        type_field_strip_lower ["type"] trim_lower true true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn generation_names_are_separator_bounded() {
        for id in [
            "org/FLUX.1",
            "text_to_image",
            "a-stable-diffusion-xl",
            "sdxl",
            "video-gen",
        ] {
            assert!(model_id_is_generation(id));
        }
        for id in [
            "influx",
            "vision",
            "vl",
            "stable.diffusion",
            "imageable",
            "videochat",
        ] {
            assert!(!model_id_is_generation(id));
        }
    }

    #[test]
    fn retains_chat_modalities_and_remembers_proven_generation_ids() {
        let items = json!([
            {"id":"catalog-test-only","metadata":{"tags":[" Video_GENeration "]}},
            {"id":"mixed","architecture":{"output_modalities":["Image","TEXT"]}},
            {"id":"unknown","capabilities":{"tags":"image"}},
            {"id":"catalog-test-only-two","architecture":{"output_modalities":["video"]}}
        ]);
        assert_eq!(chat_catalog_ids(&items), ["mixed", "unknown"]);
        assert!(is_known_non_chat_model(" CATALOG-TEST-ONLY "));
    }
}
