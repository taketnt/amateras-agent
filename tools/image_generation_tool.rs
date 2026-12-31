//! Model-facing contract only. The host supplies any implementation.
pub(super) const DEFINITIONS: &str = r####"[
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

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("FAL_IMAGE_MODEL", InputType::Text, None)]
};
