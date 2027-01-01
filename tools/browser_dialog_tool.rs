//! Model-facing contract only. The host supplies any implementation.
const DEFINITIONS: &str = r####"[
  [
    "browser-cdp",
    {
      "name": "browser_dialog",
      "description": "Accept or dismiss a native JS dialog (alert/confirm/prompt) blocking the page.\n\n**Workflow:** when a page is blocked by a native dialog the CDP supervisor captured, call this tool with ``action='accept'`` or ``action='dismiss'``.\n\n**Prompt dialogs:** pass ``prompt_text`` to supply the response string. Ignored for alert/confirm/beforeunload.\n\n**Multiple dialogs:** if more than one dialog is queued (rare — happens when a second dialog fires while the first is still open), pass ``dialog_id`` (the error lists the candidates) to disambiguate.\n\n**Availability:** only present when a CDP endpoint is attached — a local Chromium-family browser via ``/browser connect``, or ``browser.cdp_url`` in config.yaml.",
      "parameters": {
        "type": "object",
        "properties": {
          "action": {
            "type": "string",
            "enum": [
              "accept",
              "dismiss"
            ],
            "description": "'accept' clicks OK / returns the prompt text. 'dismiss' clicks Cancel / returns null from prompt(). For ``beforeunload`` dialogs: 'accept' allows the navigation, 'dismiss' keeps the page."
          },
          "prompt_text": {
            "type": "string",
            "description": "Response string for a ``prompt()`` dialog. Ignored for other dialog types.",
            "default": ""
          },
          "dialog_id": {
            "type": "string",
            "description": "Specific dialog to respond to, from the candidate ids a previous call listed. Required only when multiple dialogs are queued."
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
            name: "browser_dialog",
            icon: "💬",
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
        dialog_id,
        prompt_text,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        dialog => {},
        error => "unknown error",
        ok,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Kw {
        task_id,
    }
}

crate::native::inputs::checks! {
    Result {
        has_ok ["ok"] truthy,
    }
}
