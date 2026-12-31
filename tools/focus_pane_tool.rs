//! Model-facing contract only. The host supplies any implementation.
const DEFINITIONS: &str = r####"[
  [
    "desktop_ui",
    {
      "name": "focus_pane",
      "description": "Show a desktop pane: chat, files, terminal, review (git diff) or sessions. Use when the user asks to see one; for URLs/files use desktop_preview.",
      "parameters": {
        "type": "object",
        "properties": {
          "pane": {
            "type": "string",
            "enum": [
              "chat",
              "files",
              "terminal",
              "review",
              "sessions"
            ],
            "description": "Which pane to reveal."
          }
        },
        "required": [
          "pane"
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
            name: "focus_pane",
            icon: "🪟",
            compatibility: &[],
            handler_checked: &[],
            result_limit: None,
            asynchronous: false,
        }],
    )
};

crate::native::inputs::fields! {
    Args {
        pane => "",
    }
}
