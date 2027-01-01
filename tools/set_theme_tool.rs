//! Model-facing contract only. The host supplies any implementation.
const DEFINITIONS: &str = r####"[
  [
    "desktop_ui",
    {
      "name": "set_theme",
      "description": "Change how the Amateras desktop app looks: accent colour, light/dark mode, layout. Pass the values to apply them now; the result says what was applied. Pass picker instead to show the user an accent or layout picker card in the chat and wait for their pick. To reveal ONE pane, use focus_pane instead.",
      "parameters": {
        "type": "object",
        "properties": {
          "accent": {
            "type": "string",
            "description": "A swatch id (mono, green, cyan, violet, pink, red, orange), 'theme' for the theme's own accent, or a hex colour '#rrggbb'."
          },
          "mode": {
            "type": "string",
            "enum": [
              "light",
              "dark",
              "system"
            ]
          },
          "layout": {
            "type": "string",
            "description": "Layout preset id. Simple mode: sidebar-left, sidebar-right. Advanced mode: default, basic, focus, terminal-deck, quad. The user's saved layouts by id."
          },
          "picker": {
            "type": "string",
            "enum": [
              "accent",
              "layout"
            ],
            "description": "Show that picker card and wait for the user (up to 5 minutes). Pass it alone."
          }
        }
      }
    }
  ]
]"####;

pub(super) static SOURCE: super::schemas::Source = {
    use super::schemas::{Registration, Source};
    Source::new(
        DEFINITIONS,
        &[Registration {
            name: "set_theme",
            icon: "🎨",
            compatibility: &[],
            handler_checked: &[],
            result_limit: None,
            asynchronous: false,
        }],
    )
};

crate::native::patterns::compiled!(HEX_PATTERN, r#"^#[0-9a-fA-F]{6}$"#);

crate::native::inputs::required! {
    Values {
        accent,
        mode,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Values {
        accent ["accent"],
        mode ["mode"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Kw {
        callback,
    }
}
