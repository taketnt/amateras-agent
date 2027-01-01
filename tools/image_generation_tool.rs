//! Model-facing contract only. The host supplies any implementation.
const DEFINITIONS: &str = r####"[
  [
    "image_gen",
    {
      "name": "image_generate",
      "description": "Generate or edit images with the configured model. Edit/reference capabilities are rendered at serving time.",
      "parameters": {
        "type": "object",
        "properties": {
          "prompt": {
            "type": "string",
            "description": "The text prompt describing the desired image (text-to-image) or the edit to apply (image-to-image). Be detailed and descriptive."
          },
          "aspect_ratio": {
            "type": "string",
            "enum": [
              "landscape",
              "square",
              "portrait"
            ],
            "description": "The aspect ratio of the generated image. 'landscape' is 16:9 wide, 'portrait' is 16:9 tall, 'square' is 1:1.",
            "default": "landscape"
          }
        },
        "required": [
          "prompt"
        ]
      }
    }
  ]
]"####;

pub(super) static SOURCE: super::schemas::Source = {
    use super::schemas::{Registration, Source};
    Source::new(
        DEFINITIONS,
        &[Registration {
            name: "image_generate",
            icon: "🎨",
            compatibility: &[
                "image_url",
                "reference_image_urls",
                "upscale",
                "creativity",
                "thinking",
                "resolution",
                "intensity",
                "complexity",
                "movement",
            ],
            handler_checked: &[],
            result_limit: None,
            asynchronous: false,
        }],
    )
};

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("FAL_IMAGE_MODEL", InputType::Text, None)]
};

crate::hermes_cli::config::readers! {
    Cfg {
        image_gen,
    }
}

crate::native::failure::named! {
    ImageGenerationInterrupted: ["Exception"],
}

pub fn matches_container_home_envs(value: &str) -> bool {
    matches!(value, "DockerEnvironment" | "ModalEnvironment")
}

pub fn lookup_size_key_by_style(key: &str) -> Option<&'static str> {
    match key {
        "image_size_preset" => Some("image_size"),
        "aspect_ratio" => Some("aspect_ratio"),
        _ => None,
    }
}

crate::native::inputs::fields! {
    Args {
        image_url,
        prompt => "",
        reference_image_urls,
        upscale,
    }
    Payload {
        image,
        success,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Info {
        creative_controls || [],
        max_reference_images || 0,
        max_source_images || 0,
        modalities,
        source_image_role,
        supports_upscale,
    }
    Result {
        error,
        fallback_eligible,
        images => [],
        success,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Caps {
        creative_controls,
        max_reference_images,
        max_source_images,
        modalities,
        source_image_role,
        supports_upscale,
    }
    FalResult {
        success,
        upscaled,
    }
    Meta {
        defaults => {},
        edit_endpoint,
        edit_image_param || "image_urls",
        edit_supports,
        max_reference_images || 1,
        pinned || {},
        upscale => false,
    }
}

crate::native::inputs::required! {
    Caps {
        creative_controls,
        max_reference_images,
        max_source_images,
        modalities,
    }
    Img {
        url,
    }
    Info {
        max_reference_images,
    }
    Meta {
        size_style,
        sizes,
        supports,
    }
    Result {
        image,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Img {
        url ["url"],
    }
    Kwargs {
        image_url ["image_url"],
        reference_image_urls ["reference_image_urls"],
    }
    Result {
        image ["image"],
        images ["images"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Sources {
        image_url_or_reference_image_urls ["image_url", "reference_image_urls"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        image_gen,
    }
    Img {
        upscaled,
    }
    Kw {
        task_id,
    }
    Sources {
        image_url,
        reference_image_urls,
        upscale,
    }
    Up {
        height => "unknown",
        width => "unknown",
    }
}

crate::native::inputs::assign! {
    DebugCallData {
        set_error ["error"],
        set_generation_time ["generation_time"],
        set_images_generated ["images_generated"],
        set_success ["success"] => true,
    }
    Info {
        set_creative_controls ["creative_controls"],
        set_max_reference_images ["max_reference_images"],
        set_max_source_images ["max_source_images"],
        set_modalities ["modalities"],
        set_model ["model"],
        set_provider ["provider"],
        set_source_image_role ["source_image_role"] => "style",
        set_supports_upscale ["supports_upscale"],
    }
    Kwargs {
        set_image_url ["image_url"],
        set_model ["model"],
        set_reference_image_urls ["reference_image_urls"],
        set_upscale ["upscale"],
    }
    Payload {
        set_prompt ["prompt"],
        set_seed ["seed"],
    }
    Properties {
        set_image_url ["image_url"],
        set_prompt ["prompt"],
        set_reference_image_urls ["reference_image_urls"],
        set_upscale ["upscale"],
    }
}

crate::native::inputs::checks! {
    Caps {
        has_creative_controls ["creative_controls"] truthy,
        has_max_reference_images ["max_reference_images"] truthy,
        has_max_source_images ["max_source_images"] truthy,
        has_modalities ["modalities"] truthy,
        has_supports_upscale ["supports_upscale"] truthy,
        source_image_role_is_style ["source_image_role"] eq => "style",
    }
    FalResult {
        has_upscaled ["upscaled"] truthy,
    }
    Info {
        has_supports_upscale ["supports_upscale"] truthy,
        source_image_role_is_style ["source_image_role"] eq => "style",
    }
    Meta {
        has_edit_endpoint ["edit_endpoint"] truthy,
    }
    Sources {
        has_image_url ["image_url"] truthy,
        has_reference_image_urls ["reference_image_urls"] truthy,
    }
}
