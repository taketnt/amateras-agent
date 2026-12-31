//! Model-facing contract only. The host supplies any implementation.
pub(super) const DEFINITIONS: &str = r####"[
  [
    "desktop_ui",
    {
      "name": "read_window_below",
      "description": "Identify the app window behind the Amateras desktop window (what the user is in). JSON: {window: {app, title, bounds, id}, frontmost, platform}. title may be empty when the OS withholds it (noted in `note`); where windows cannot be enumerated at all, {error, platform} says what would fix it — relay that instead of retrying. Metadata only; never captures pixels.",
      "parameters": {
        "type": "object",
        "properties": {}
      }
    }
  ]
]"####;
