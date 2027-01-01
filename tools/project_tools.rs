//! Model-facing contract only. The host supplies any implementation.
const DEFINITIONS: &str = r####"[
  [
    "project",
    {
      "name": "desktop_project",
      "description": "Create or switch desktop Projects (named workspaces). create: make one; pass path to anchor it to a repo/folder. This chat stays where it is and the active project is unchanged. switch: move this chat into an existing project by name/slug/id (the chat's workspace moves there, the sidebar follows); the intentional way to move the session, not `cd`. list: all projects + which one this chat is in.",
      "parameters": {
        "type": "object",
        "properties": {
          "action": {
            "type": "string",
            "enum": [
              "create",
              "switch",
              "list"
            ]
          },
          "name": {
            "type": "string",
            "description": "create: human name. switch: name, slug, or id."
          },
          "path": {
            "type": "string",
            "description": "create: repo/folder to anchor to."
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
            name: "desktop_project",
            icon: "⚡",
            compatibility: &[],
            handler_checked: &[],
            result_limit: None,
            asynchronous: false,
        }],
    )
};

crate::native::inputs::fields! {
    Args {
        action || "",
        name => "",
        path,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Overrides {
        cwd,
        host_workspace,
    }
}

crate::native::inputs::required! {
    Overrides {
        cwd_source,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Overrides {
        cwd_source ["cwd_source"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Kw {
        task_id,
    }
}

crate::native::inputs::assign! {
    Result {
        set_not_moved_reason ["not_moved_reason"],
        set_note ["note"],
    }
}

crate::native::inputs::normalized! {
    Args {
        action_strip ["action"] trim false true => "",
    }
}
