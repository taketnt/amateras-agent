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
            "flags": [],
            "help": "Bare plugin catalog entry name (see `amateras plugins search`), Git URL, or owner/repo shorthand (e.g. anpicasso/amateras-plugin-chrome-profiles)"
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
            ],
            "help": "Install exactly one immutable 40-character Git commit SHA"
          },
          {
            "key": "allow_removed",
            "flags": [
              "--allow-removed"
            ],
            "action": "store_true",
            "help": "DANGEROUS: bypass the catalog removed-plugin blocklist check"
          },
          {
            "key": "no_deps",
            "flags": [
              "--no-deps"
            ],
            "action": "store_true",
            "help": "Download without dependency consent and leave disabled; cannot replace an active plugin"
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
            "action": "store_true",
            "help": "Auto-enable the plugin after install (skip confirmation prompt)"
          },
          {
            "key": "no_enable",
            "flags": [
              "--no-enable"
            ],
            "action": "store_true",
            "help": "Install disabled (skip confirmation prompt); enable later with `amateras plugins enable <name>`"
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
            "n": "?",
            "help": "Query matched against entry names, descriptions and declared tools (omit to list the whole catalog)"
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
            "action": "store_true",
            "help": "Fail on drift without updating the manifest"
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
            "flags": [],
            "help": "Path to the plugin directory"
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
            ],
            "help": "The plugin-catalog entry being admitted: its maintainer-reviewed scanner findings (reviewed_scan_findings) apply when the directory is checked out at the entry's sha"
          },
          {
            "key": "require_sdk",
            "flags": [
              "--require-sdk"
            ],
            "action": "store_true",
            "help": "Require SDK declarations, SDK-only Amateras imports and matching capability lists"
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
            "n": "?",
            "help": "Plugin name to update (default: list every plugin with an update and offer them all)"
          },
          {
            "key": "yes",
            "flags": [
              "--yes",
              "-y"
            ],
            "action": "store_true",
            "help": "With no name: update everything listed without the confirmation question (required without a terminal)"
          },
          {
            "key": "force",
            "flags": [
              "--force",
              "-f"
            ],
            "action": "store_true",
            "help": "Apply the update even when the security scan returns a caution verdict (a dangerous verdict still blocks). Without it, a terminal asks first"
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
            ],
            "help": "Omit to show the current setting"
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
            "flags": [],
            "help": "Self-cloned plugin directory name"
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
            "flags": [],
            "help": "Plugin name"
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
            "action": "store_true",
            "help": "Print machine-readable JSON (the receipt-section shape)"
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
            "flags": [],
            "help": "Plugin directory name to remove"
          },
          {
            "key": "force",
            "flags": [
              "--force",
              "-f"
            ],
            "action": "store_true",
            "help": "Remove it even while it is running a profile elsewhere"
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
            "action": "store_true",
            "help": "Show only enabled plugins"
          },
          {
            "key": "user",
            "flags": [
              "--user"
            ],
            "action": "store_true",
            "help": "Show only user-installed plugins (including git plugins)"
          },
          {
            "key": "no_bundled",
            "flags": [
              "--no-bundled"
            ],
            "action": "store_true",
            "help": "Hide bundled plugins"
          },
          {
            "key": "plain",
            "flags": [
              "--plain"
            ],
            "action": "store_true",
            "help": "Print compact plain-text output instead of a Rich table"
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
            "flags": [],
            "help": "Plugin name to enable"
          },
          {
            "key": "allow_tool_override",
            "flags": [
              "--allow-tool-override"
            ],
            "action": "store_true",
            "help": "Grant this plugin permission to replace built-in tools (e.g. shell_exec, write_file). Skips the confirmation prompt."
          },
          {
            "key": "no_allow_tool_override",
            "flags": [
              "--no-allow-tool-override"
            ],
            "action": "store_true",
            "help": "Enable without granting built-in tool override (skip prompt)."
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
            "flags": [],
            "help": "Plugin name to disable"
          },
          {
            "key": "force",
            "flags": [
              "--force",
              "-f"
            ],
            "action": "store_true",
            "help": "Disable it even while it is running a profile elsewhere"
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
            "n": "?",
            "help": "Plugin id to inspect (omit to list all plugins with capabilities)"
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
            "n": "?",
            "help": "Plugin id (required with --pause/--resume)"
          },
          {
            "key": "pause",
            "flags": [
              "--pause"
            ],
            "help": "Stop running TASK until resumed"
          },
          {
            "key": "resume",
            "flags": [
              "--resume"
            ],
            "help": "Resume a paused TASK"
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
            "n": "?",
            "help": "Plugin path or installed plugin id (default: current directory)"
          },
          {
            "key": "ci",
            "flags": [
              "--ci"
            ],
            "action": "store_true",
            "help": "Exit non-zero when validation reports an error"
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
                "action": "store_true",
                "help": "Only include plugins currently in plugins.enabled"
              },
              {
                "key": "name",
                "flags": [
                  "--name"
                ],
                "help": "Pack name to embed in the exported YAML"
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
            "flags": [],
            "help": "Plugin name or key to configure"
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
    SCHEMA.get_or_init(|| serde_json::from_str(SPEC).expect("invalid plugins argument schema"))
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
