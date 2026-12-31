//! Model-facing contract only. The host supplies any implementation.
const DEFINITIONS: &str = r####"[
  [
    "desktop_ui",
    {
      "name": "show_tip",
      "description": "Point at one desktop UI element with a small arrow bubble (no dimming or tour). For when a sentence is clearer with a finger on its subject. Get selectors from tour(action='targets'), prefer stable:true, never guess. One tip at a time (new replaces last); say the same thing in chat too — the bubble is a pointer, not the message. Sparingly: a bubble every turn stops being read.",
      "parameters": {
        "type": "object",
        "properties": {
          "text": {
            "type": "string",
            "description": "The one-sentence bubble text."
          },
          "selector": {
            "type": "string",
            "description": "Selector from tour targets."
          },
          "title": {
            "type": "string",
            "description": "Optional heading."
          },
          "side": {
            "type": "string",
            "enum": [
              "top",
              "right",
              "bottom",
              "left"
            ],
            "description": "Omit for 'top'; flips at screen edges."
          }
        },
        "required": [
          "text",
          "selector"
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
            name: "show_tip",
            icon: "💡",
            compatibility: &[],
            handler_checked: &["text", "selector"],
            result_limit: None,
            asynchronous: false,
        }],
    )
};
