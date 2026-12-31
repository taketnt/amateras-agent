//! Model-facing contract only. The host supplies any implementation.
const DEFINITIONS: &str = r####"[
  [
    "video_gen",
    {
      "name": "video_generate",
      "description": "(rebuilt at get_definitions() time — see _build_dynamic_video_schema)",
      "parameters": {
        "type": "object",
        "properties": {
          "prompt": {
            "type": "string",
            "description": "Text instruction describing the desired video, motion, subject, style, camera movement, etc."
          },
          "duration": {
            "type": "integer",
            "description": "Desired video duration in seconds. Providers clamp to their supported range. Omit for the provider default."
          },
          "aspect_ratio": {
            "type": "string",
            "enum": [
              "16:9",
              "9:16",
              "1:1",
              "4:3",
              "3:4",
              "3:2",
              "2:3",
              "21:9"
            ],
            "description": "Output aspect ratio.",
            "default": "16:9"
          },
          "resolution": {
            "type": "string",
            "enum": [
              "480p",
              "540p",
              "720p",
              "768p",
              "1080p"
            ],
            "description": "Output resolution.",
            "default": "720p"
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
            name: "video_generate",
            icon: "🎬",
            compatibility: &[
                "model_options",
                "operation",
                "video_url",
                "audio_url",
                "source_request_id",
                "image_url",
                "reference_image_urls",
                "reference_video_urls",
                "reference_audio_urls",
                "end_image_url",
                "camera_motion",
                "negative_prompt",
                "audio",
                "seed",
                "upscale",
            ],
            handler_checked: &[],
            result_limit: None,
            asynchronous: false,
        }],
    )
};

pub fn lookup_reference_descriptions(key: &str) -> Option<&'static str> {
    match key {
        "image" => Some("Reference images (subjects, characters, style)"),
        "video" => Some("Reference video clips (motion, camera, appearance)"),
        "audio" => Some("Reference audio clips (voice, music, rhythm)"),
        _ => None,
    }
}

crate::native::inputs::fields! {
    Args {
        aspect_ratio,
        audio,
        camera_motion,
        duration,
        end_image_url,
        image_url,
        model_options,
        negative_prompt || "",
        prompt || "",
        resolution,
        seed,
        upscale,
        video_url,
    }
}
