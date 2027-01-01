//! Model-facing contract only. The host supplies any implementation.
const DEFINITIONS: &str = r####"[
  [
    "vision",
    {
      "name": "vision_analyze",
      "description": "Load an image into the conversation so you can see it. Call it any time the user references an image — then answer from what you see.",
      "parameters": {
        "type": "object",
        "properties": {
          "image_url": {
            "type": "string",
            "description": "Image URL (http/https), local file path, or data: URL to load."
          },
          "question": {
            "type": "string",
            "description": "Your question or request about the image."
          },
          "region": {
            "type": "array",
            "items": {
              "type": "integer"
            },
            "minItems": 4,
            "maxItems": 4,
            "description": "Optional [x1, y1, x2, y2] crop in ORIGINAL-image pixel coordinates, applied before any downscaling — the crop keeps full resolution. Load the full image first, then re-call with a region to zoom into small text or fine detail."
          }
        },
        "required": [
          "image_url",
          "question"
        ]
      }
    }
  ],
  [
    "video",
    {
      "name": "video_analyze",
      "description": "Analyze a video from a URL or local file path using a multimodal AI model. Sends the video to a video-capable model (e.g. Gemini) for understanding. Use this for video files — for images, use vision_analyze instead. Supports mp4, webm, mov, avi, mkv, mpeg formats. Note: large videos (>20 MB) may be slow; max ~50 MB.",
      "parameters": {
        "type": "object",
        "properties": {
          "video_url": {
            "type": "string",
            "description": "Video URL (http/https) or local file path to analyze."
          },
          "question": {
            "type": "string",
            "description": "Your specific question about the video. The AI will describe what happens in the video and answer your question."
          }
        },
        "required": [
          "video_url",
          "question"
        ]
      }
    }
  ]
]"####;

pub(super) static SOURCE: super::schemas::Source = {
    use super::schemas::{Registration, Source};
    Source::new(
        DEFINITIONS,
        &[
            Registration {
                name: "vision_analyze",
                icon: "👁️",
                compatibility: &[],
                handler_checked: &["question"],
                result_limit: None,
                asynchronous: true,
            },
            Registration {
                name: "video_analyze",
                icon: "🎬",
                compatibility: &[],
                handler_checked: &["question"],
                result_limit: None,
                asynchronous: true,
            },
        ],
    )
};

crate::hermes_cli::config::readers! {
    VisionCfg {
        timeout,
        temperature,
    }
}

crate::native::records::snapshot! {
    pub struct PreparedImage {
        path: std::path::PathBuf,
        mime: Option<String>,
        size_bytes: i64,
        crop_offset: serde_json::Map<String, serde_json::Value>,
    }
}

pub fn lookup_video_mime_types(key: &str) -> Option<&'static str> {
    match key {
        ".mp4" | ".avi" | ".mkv" => Some("video/mp4"),
        ".webm" => Some("video/webm"),
        ".mov" => Some("video/mov"),
        ".mpeg" | ".mpg" => Some("video/mpeg"),
        _ => None,
    }
}

pub fn matches_gemini_providers(value: &str) -> bool {
    matches!(
        value,
        "google" | "gemini" | "google-gemini" | "google-vertex-gemini"
    )
}

pub const ORDERED_SIZE_ERROR_HINTS: &[&str] = &[
    "too large",
    "payload",
    "413",
    "content_too_large",
    "request_too_large",
    "exceeds",
    "size limit",
];

crate::native::inputs::fields! {
    Args {
        image_url => "",
        question => "",
        region,
        video_url => "",
    }
}

pub const VISION_MAX_DOWNLOAD_BYTES: usize = 50 * 1024 * 1024;
pub const MAX_BASE64_BYTES: usize = 20 * 1024 * 1024;
pub const EMBED_MAX_DIMENSION: usize = 1568;
pub const RESIZE_TARGET_BYTES: usize = 5 * 1024 * 1024;
pub const MAX_VIDEO_BASE64_BYTES: usize = 50 * 1024 * 1024;
pub const VIDEO_SIZE_WARN_BYTES: usize = 20 * 1024 * 1024;

crate::native::inputs::required! {
    Blocked {
        message,
    }
    CropOffset {
        x,
        y,
    }
    ScaleInfo {
        new_height,
        new_width,
        orig_height,
        orig_width,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Kw {
        task_id,
    }
}

crate::native::inputs::assign! {
    DebugCallData {
        set_error ["error"],
        set_image_size_bytes ["image_size_bytes"],
        set_video_size_bytes ["video_size_bytes"],
    }
    Failure {
        set_source_unavailable ["source_unavailable"] => true,
    }
    Result {
        set_scale_note ["scale_note"],
    }
}
