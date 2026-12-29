//! plugins argument definitions. Execution belongs to the registered handler.
use serde_json::Value;
use std::sync::OnceLock;

const SPEC: &str = r###"[
  {
    "name": "plugins",
    "aliases": [],
    "help": "Manage and validate plugins",
    "args": [],
    "children": [
      {
        "name": "install",
        "aliases": [],
        "help": "Install a plugin from the curated catalog, a Git URL, or owner/repo",
        "args": [
          {
            "key": "identifier",
            "flags": []
          },
          {
            "key": "force",
            "flags": [
              "--force",
              "-f"
            ],
            "action": "store_true"
          },
          {
            "key": "ref",
            "flags": [
              "--ref"
            ]
          },
          {
            "key": "allow_removed",
            "flags": [
              "--allow-removed"
            ],
            "action": "store_true"
          },
          {
            "key": "no_deps",
            "flags": [
              "--no-deps"
            ],
            "action": "store_true"
          },
          {
            "key": "yes_deps",
            "flags": [
              "--yes-deps"
            ],
            "action": "store_true"
          },
          {
            "key": "enable",
            "flags": [
              "--enable"
            ],
            "action": "store_true"
          },
          {
            "key": "no_enable",
            "flags": [
              "--no-enable"
            ],
            "action": "store_true"
          }
        ],
        "children": [],
        "defaults": {
          "identifier": null,
          "force": false,
          "ref": null,
          "allow_removed": false,
          "no_deps": false,
          "yes_deps": false,
          "enable": false,
          "no_enable": false
        },
        "dest": "",
        "groups": [
          {
            "required": false,
            "members": [
              4,
              5
            ]
          },
          {
            "required": false,
            "members": [
              6,
              7
            ]
          }
        ]
      },
      {
        "name": "search",
        "aliases": [],
        "help": "Search the curated Amateras plugin catalog",
        "args": [
          {
            "key": "term",
            "flags": [],
            "n": "?"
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
          "term": "",
          "json": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "browse",
        "aliases": [],
        "help": "List every curated plugin catalog entry",
        "args": [],
        "children": [],
        "defaults": {},
        "dest": "",
        "groups": []
      },
      {
        "name": "manifest",
        "aliases": [],
        "help": "Update capability lists from a trusted local SDK package (imports Python code)",
        "args": [
          {
            "key": "path",
            "flags": []
          },
          {
            "key": "check",
            "flags": [
              "--check"
            ],
            "action": "store_true"
          }
        ],
        "children": [],
        "defaults": {
          "path": null,
          "check": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "validate",
        "aliases": [],
        "help": "Validate a plugin directory for catalog admission (CI gate)",
        "args": [
          {
            "key": "path",
            "flags": []
          },
          {
            "key": "install_deps",
            "flags": [
              "--install-deps"
            ],
            "action": "store_true"
          },
          {
            "key": "catalog_entry",
            "flags": [
              "--catalog-entry"
            ]
          },
          {
            "key": "require_sdk",
            "flags": [
              "--require-sdk"
            ],
            "action": "store_true"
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
          "path": null,
          "install_deps": false,
          "catalog_entry": null,
          "require_sdk": false,
          "json": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "update",
        "aliases": [],
        "help": "Update an installed plugin, or with no name every plugin that has an update",
        "args": [
          {
            "key": "name",
            "flags": [],
            "n": "?"
          },
          {
            "key": "yes",
            "flags": [
              "--yes",
              "-y"
            ],
            "action": "store_true"
          },
          {
            "key": "force",
            "flags": [
              "--force",
              "-f"
            ],
            "action": "store_true"
          }
        ],
        "children": [],
        "defaults": {
          "name": null,
          "yes": false,
          "force": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "auto-update",
        "aliases": [
          "autoupdate"
        ],
        "help": "Show or set unattended plugin updates (plugins.auto_apply)",
        "args": [
          {
            "key": "state",
            "flags": [],
            "n": "?",
            "choices": [
              "on",
              "off"
            ]
          }
        ],
        "children": [],
        "defaults": {
          "state": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "adopt",
        "aliases": [],
        "help": "Adopt a self-cloned plugin dir into provenance tracking",
        "args": [
          {
            "key": "name",
            "flags": []
          }
        ],
        "children": [],
        "defaults": {
          "name": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "trust-update-url",
        "aliases": [],
        "help": "Confirm a changed plugin update_url into the saved tag",
        "args": [
          {
            "key": "name",
            "flags": []
          }
        ],
        "children": [],
        "defaults": {
          "name": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "check-updates",
        "aliases": [
          "check"
        ],
        "help": "Check whether installed plugins have updates (read-only)",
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
        "name": "remove",
        "aliases": [
          "rm",
          "uninstall"
        ],
        "help": "Remove an installed plugin",
        "args": [
          {
            "key": "name",
            "flags": []
          },
          {
            "key": "force",
            "flags": [
              "--force",
              "-f"
            ],
            "action": "store_true"
          }
        ],
        "children": [],
        "defaults": {
          "name": null,
          "force": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "list",
        "aliases": [
          "ls"
        ],
        "help": "List installed plugins",
        "args": [
          {
            "key": "enabled",
            "flags": [
              "--enabled"
            ],
            "action": "store_true"
          },
          {
            "key": "user",
            "flags": [
              "--user"
            ],
            "action": "store_true"
          },
          {
            "key": "no_bundled",
            "flags": [
              "--no-bundled"
            ],
            "action": "store_true"
          },
          {
            "key": "plain",
            "flags": [
              "--plain"
            ],
            "action": "store_true"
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
          "enabled": false,
          "user": false,
          "no_bundled": false,
          "plain": false,
          "json": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "enable",
        "aliases": [],
        "help": "Enable a disabled plugin",
        "args": [
          {
            "key": "name",
            "flags": []
          },
          {
            "key": "allow_tool_override",
            "flags": [
              "--allow-tool-override"
            ],
            "action": "store_true"
          },
          {
            "key": "no_allow_tool_override",
            "flags": [
              "--no-allow-tool-override"
            ],
            "action": "store_true"
          }
        ],
        "children": [],
        "defaults": {
          "name": null,
          "allow_tool_override": false,
          "no_allow_tool_override": false
        },
        "dest": "",
        "groups": [
          {
            "required": false,
            "members": [
              1,
              2
            ]
          }
        ]
      },
      {
        "name": "disable",
        "aliases": [],
        "help": "Disable a plugin without removing it",
        "args": [
          {
            "key": "name",
            "flags": []
          },
          {
            "key": "force",
            "flags": [
              "--force",
              "-f"
            ],
            "action": "store_true"
          }
        ],
        "children": [],
        "defaults": {
          "name": null,
          "force": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "capabilities",
        "aliases": [],
        "help": "Show declared vs granted capabilities per plugin",
        "args": [
          {
            "key": "name",
            "flags": [],
            "n": "?"
          }
        ],
        "children": [],
        "defaults": {
          "name": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "idle-tasks",
        "aliases": [],
        "help": "List plugin idle tasks (ctx.register_idle_task) or pause/resume one",
        "args": [
          {
            "key": "name",
            "flags": [],
            "n": "?"
          },
          {
            "key": "pause",
            "flags": [
              "--pause"
            ]
          },
          {
            "key": "resume",
            "flags": [
              "--resume"
            ]
          }
        ],
        "children": [],
        "defaults": {
          "name": null,
          "pause": null,
          "resume": null
        },
        "dest": "",
        "groups": [
          {
            "required": false,
            "members": [
              1,
              2
            ]
          }
        ]
      },
      {
        "name": "doctor",
        "aliases": [],
        "help": "Validate a plugin with the real runtime contracts",
        "args": [
          {
            "key": "target",
            "flags": [],
            "n": "?"
          },
          {
            "key": "ci",
            "flags": [
              "--ci"
            ],
            "action": "store_true"
          }
        ],
        "children": [],
        "defaults": {
          "target": ".",
          "ci": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "pack",
        "aliases": [],
        "help": "Declarative, shareable plugin sets (amateras-pack.yaml)",
        "args": [],
        "children": [
          {
            "name": "install",
            "aliases": [],
            "help": "Review and install a pack from a file path or https URL",
            "args": [
              {
                "key": "source",
                "flags": []
              },
              {
                "key": "force",
                "flags": [
                  "--force",
                  "-f"
                ],
                "action": "store_true"
              }
            ],
            "children": [],
            "defaults": {
              "source": null,
              "force": false
            },
            "dest": "",
            "groups": []
          },
          {
            "name": "export",
            "aliases": [],
            "help": "Emit a pack YAML for the current install on stdout",
            "args": [
              {
                "key": "enabled_only",
                "flags": [
                  "--enabled-only"
                ],
                "action": "store_true"
              },
              {
                "key": "name",
                "flags": [
                  "--name"
                ]
              }
            ],
            "children": [],
            "defaults": {
              "enabled_only": false,
              "name": "my-amateras-pack"
            },
            "dest": "",
            "groups": []
          },
          {
            "name": "show",
            "aliases": [],
            "help": "Dry-run: parse and display a pack without installing",
            "args": [
              {
                "key": "source",
                "flags": []
              }
            ],
            "children": [],
            "defaults": {
              "source": null
            },
            "dest": "",
            "groups": []
          }
        ],
        "defaults": {},
        "dest": "pack_action",
        "groups": []
      },
      {
        "name": "show",
        "aliases": [
          "info"
        ],
        "help": "Show details for a single plugin (including emits/listens)",
        "args": [
          {
            "key": "name",
            "flags": []
          }
        ],
        "children": [],
        "defaults": {
          "name": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "config",
        "aliases": [
          "configure",
          "settings"
        ],
        "help": "View and edit a plugin's settings",
        "args": [
          {
            "key": "name",
            "flags": []
          }
        ],
        "children": [],
        "defaults": {
          "name": null
        },
        "dest": "",
        "groups": []
      }
    ],
    "defaults": {},
    "dest": "plugins_action",
    "groups": []
  }
]"###;

pub fn commands() -> &'static [Value] {
    static SCHEMA: OnceLock<Vec<Value>> = OnceLock::new();
    SCHEMA.get_or_init(|| {
        serde_json::from_str(SPEC).expect("invalid plugins argument schema")
    })
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
