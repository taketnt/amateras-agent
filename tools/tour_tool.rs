//! Model-facing contract only. The host supplies any implementation.
const DEFINITIONS: &str = r####"[
  [
    "desktop_ui",
    {
      "name": "gui_tour",
      "description": "Run a guided desktop GUI tour: dim the screen, highlight elements, add popovers. Surfaces: 'app' (Amateras itself) or 'preview' (the page in the preview pane). A general look around the app is ONE call: action='start' with no steps runs the app's built-in tour (preset 'quick' or 'full', default full). For a custom tour, call action='targets' first — prefer targets marked stable:true (their selectors survive re-renders); re-scan if one stops matching. Then narrate with action='show' (one highlight per call, replaces the last — pair each with a chat message) or hand over with action='start' + steps (user gets Next/Prev; 'next'/'prev' also page it). 'stop' clears. Use for how-does-X-work / where-is-Y walkthroughs.",
      "parameters": {
        "type": "object",
        "properties": {
          "action": {
            "type": "string",
            "enum": [
              "targets",
              "show",
              "start",
              "next",
              "prev",
              "stop"
            ],
            "description": "start alone runs the built-in tour; targets first for custom steps."
          },
          "surface": {
            "type": "string",
            "enum": [
              "app",
              "preview"
            ],
            "description": "'app' or 'preview'.",
            "default": "app"
          },
          "selector": {
            "type": "string",
            "description": "show: selector from targets (prefer stable). Omit = centered narration."
          },
          "title": {
            "type": "string",
            "description": "show: popover title."
          },
          "text": {
            "type": "string",
            "description": "show: popover body."
          },
          "side": {
            "type": "string",
            "enum": [
              "top",
              "right",
              "bottom",
              "left"
            ],
            "description": "show: popover side; omit to auto-place."
          },
          "steps": {
            "type": "array",
            "items": {
              "type": "object",
              "properties": {
                "selector": {
                  "type": "string",
                  "description": "Element to highlight; omit = centered narration."
                },
                "title": {
                  "type": "string",
                  "description": "Popover title."
                },
                "text": {
                  "type": "string",
                  "description": "Popover body."
                },
                "side": {
                  "type": "string",
                  "enum": [
                    "top",
                    "right",
                    "bottom",
                    "left"
                  ],
                  "description": "Popover side; omit to auto-place."
                }
              }
            },
            "description": "start: ordered steps; omit for the built-in tour."
          },
          "preset": {
            "type": "string",
            "enum": [
              "quick",
              "full"
            ],
            "description": "start without steps: 'quick' (four essentials) or 'full'."
          },
          "step_index": {
            "type": "integer",
            "description": "start: 0-indexed first step."
          }
        },
        "required": [
          "action"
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
            name: "gui_tour",
            icon: "🧭",
            compatibility: &[],
            handler_checked: &[],
            result_limit: None,
            asynchronous: false,
        }],
    )
};

crate::native::inputs::fields! {
    Args {
        action => "",
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Step {
        selector,
        text,
        title,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Step {
        selector_or_title_or_text ["selector", "title", "text"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Kw {
        callback,
    }
}
