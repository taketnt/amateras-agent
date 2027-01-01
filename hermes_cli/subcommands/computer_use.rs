//! computer-use argument definitions. Execution belongs to the registered handler.

const SPEC: &str = r###"[
  {
    "name": "computer-use",
    "aliases": [],
    "help": "Manage the Computer Use (cua-driver) backend (macOS/Windows/Linux)",
    "args": [],
    "children": [
      {
        "name": "install",
        "aliases": [],
        "help": "Install or repair the cua-driver binary (macOS/Windows/Linux)",
        "args": [
          {
            "key": "upgrade",
            "flags": [
              "--upgrade"
            ],
            "action": "store_true",
            "help": "Reconcile cua-driver with Amateras' pinned PM package and repair host setup."
          }
        ],
        "children": [],
        "defaults": {
          "upgrade": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "status",
        "aliases": [],
        "help": "Check the selected cua-driver and its runtime contract",
        "args": [],
        "children": [],
        "defaults": {},
        "dest": "",
        "groups": []
      },
      {
        "name": "doctor",
        "aliases": [],
        "help": "Run cua-driver `health_report` and surface the check matrix",
        "args": [
          {
            "key": "include",
            "flags": [
              "--include"
            ],
            "action": "append",
            "help": "Run only the listed checks. Repeat for multiple (e.g. --include tcc_accessibility --include bundle_identity). Unknown names are reported by cua-driver.",
            "metavar": "CHECK"
          },
          {
            "key": "skip",
            "flags": [
              "--skip"
            ],
            "action": "append",
            "help": "Skip the listed checks. Repeat for multiple. Wins over --include.",
            "metavar": "CHECK"
          },
          {
            "key": "json",
            "flags": [
              "--json"
            ],
            "action": "store_true"
          }
        ],
        "children": [],
        "defaults": {
          "include": [],
          "skip": [],
          "json": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "permissions",
        "aliases": [],
        "help": "Check or grant macOS Accessibility + Screen Recording (macOS)",
        "args": [],
        "children": [
          {
            "name": "status",
            "aliases": [],
            "help": "Report Accessibility + Screen Recording grant state (read-only)",
            "args": [
              {
                "key": "json",
                "flags": [
                  "--json"
                ],
                "action": "store_true"
              }
            ],
            "children": [],
            "defaults": {
              "json": false
            },
            "dest": "",
            "groups": []
          },
          {
            "name": "grant",
            "aliases": [],
            "help": "Request the grants (opens the dialog attributed to CuaDriver)",
            "args": [],
            "children": [],
            "defaults": {},
            "dest": "",
            "groups": []
          }
        ],
        "defaults": {},
        "dest": "computer_use_perms_action",
        "groups": []
      }
    ],
    "defaults": {},
    "dest": "computer_use_action",
    "groups": []
  }
]"###;

super::_shared::define_commands!(SPEC, computer_use_screen);

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("AMATERAS_CUA_DRIVER_CMD", InputType::Text, None)]
};

crate::native::inputs::required! {
    St {
        accessibility,
        can_grant,
        checks,
        error,
        installed,
        platform,
        platform_supported,
        ready,
        screen_recording,
        version,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Contract {
        ready,
        reason || "runtime contract is incomplete",
        version || "",
    }
}

crate::native::inputs::checks! {
    Contract {
        has_ready ["ready"] truthy,
    }
}
