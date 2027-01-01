//! Model-facing contract only. The host supplies any implementation.
const DEFINITIONS: &str = r####"[
  [
    "desktop_ui",
    {
      "name": "annotate_preview",
      "description": "Highlight preview-pane elements with lasting marks (drive_preview's fade). Point at findings, flag what you're about to change, keep your place. Use the refs from drive_preview action='elements'. add: outline one element (optional short label — a word or two, drawn on the page). hold: freeze the whole visible field, every element outlined and named. remove/clear: take one/all down. Marks follow their element on scroll; navigation clears them.",
      "parameters": {
        "type": "object",
        "properties": {
          "action": {
            "type": "string",
            "enum": [
              "add",
              "hold",
              "remove",
              "clear"
            ],
            "default": "add"
          },
          "ref": {
            "type": "string",
            "description": "Ref from drive_preview elements."
          },
          "selector": {
            "type": "string",
            "description": "CSS selector fallback. Prefer ref."
          },
          "label": {
            "type": "string",
            "description": "Optional caption, e.g. 'cheapest'."
          }
        },
        "required": []
      }
    }
  ]
]"####;

pub(super) static SOURCE: super::schemas::Source = {
    use super::schemas::{Registration, Source};
    Source::new(
        DEFINITIONS,
        &[Registration {
            name: "annotate_preview",
            icon: "🔖",
            compatibility: &[],
            handler_checked: &[],
            result_limit: None,
            asynchronous: false,
        }],
    )
};

pub fn lookup_wire(key: &str) -> Option<&'static str> {
    match key {
        "add" => Some("pin"),
        "hold" => Some("hold"),
        "remove" | "clear" => Some("unpin"),
        _ => None,
    }
}

crate::native::inputs::fields! {
    Args {
        action => "add",
        label,
        ref_field ["ref"],
        selector,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Kw {
        callback,
    }
}
