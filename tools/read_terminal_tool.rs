//! Model-facing contract only. The host supplies any implementation.
const DEFINITIONS: &str = r####"[
  [
    "desktop_ui",
    {
      "name": "read_terminal",
      "description": "Read the in-app terminal pane beside this chat. No args = visible screen + total_lines; page scrollback with start_line (0 = oldest) + count. JSON: {total_lines, start, end, viewport_rows, cursor_row, text}.",
      "parameters": {
        "type": "object",
        "properties": {
          "start_line": {
            "type": "integer",
            "description": "0-indexed first line (0 = oldest). Omit for the visible screen."
          },
          "count": {
            "type": "integer",
            "description": "Lines to read from start_line. Defaults to the visible row count."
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
            name: "read_terminal",
            icon: "🖥️",
            compatibility: &[],
            handler_checked: &[],
            result_limit: None,
            asynchronous: false,
        }],
    )
};

crate::native::inputs::fields! {
    Args {
        count,
        start_line,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Kw {
        callback,
    }
}
