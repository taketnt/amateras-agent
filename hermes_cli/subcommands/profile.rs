//! profile argument definitions. Execution belongs to the registered handler.
use serde_json::Value;
use std::sync::OnceLock;

const SPEC: &str = r###"[
  {
    "name": "profile",
    "aliases": [],
    "help": "Manage profiles — multiple isolated Amateras instances",
    "args": [],
    "children": [
      {
        "name": "list",
        "aliases": [],
        "help": "List all profiles",
        "args": [],
        "children": [],
        "defaults": {},
        "dest": "",
        "groups": []
      },
      {
        "name": "use",
        "aliases": [],
        "help": "Set sticky default profile",
        "args": [
          {
            "key": "profile_name",
            "flags": []
          }
        ],
        "children": [],
        "defaults": {
          "profile_name": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "create",
        "aliases": [],
        "help": "Create a new profile",
        "args": [
          {
            "key": "profile_name",
            "flags": []
          },
          {
            "key": "clone",
            "flags": [
              "--clone"
            ],
            "action": "store_true"
          },
          {
            "key": "clone_all",
            "flags": [
              "--clone-all"
            ],
            "action": "store_true"
          },
          {
            "key": "clone_from",
            "flags": [
              "--clone-from"
            ]
          },
          {
            "key": "clone_channels",
            "flags": [
              "--clone-channels"
            ],
            "action": "store_true"
          },
          {
            "key": "sync_imports",
            "flags": [
              "--sync-imports"
            ],
            "action": "store_true"
          },
          {
            "key": "no_alias",
            "flags": [
              "--no-alias"
            ],
            "action": "store_true"
          },
          {
            "key": "isolated_auth",
            "flags": [
              "--isolated-auth"
            ],
            "action": "store_true"
          },
          {
            "key": "no_credentials",
            "flags": [
              "--no-credentials"
            ],
            "action": "store_true"
          },
          {
            "key": "no_skills",
            "flags": [
              "--no-skills"
            ],
            "action": "store_true"
          },
          {
            "key": "description",
            "flags": [
              "--description"
            ]
          }
        ],
        "children": [],
        "defaults": {
          "profile_name": null,
          "clone": false,
          "clone_all": false,
          "clone_from": null,
          "clone_channels": false,
          "sync_imports": false,
          "no_alias": false,
          "isolated_auth": false,
          "no_credentials": false,
          "no_skills": false,
          "description": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "delete",
        "aliases": [],
        "help": "Delete a profile",
        "args": [
          {
            "key": "profile_name",
            "flags": []
          },
          {
            "key": "yes",
            "flags": [
              "-y",
              "--yes"
            ],
            "action": "store_true"
          }
        ],
        "children": [],
        "defaults": {
          "profile_name": null,
          "yes": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "describe",
        "aliases": [],
        "help": "Read or set a profile's description (used by the kanban orchestrator)",
        "args": [
          {
            "key": "profile_name",
            "flags": [],
            "n": "?"
          },
          {
            "key": "text",
            "flags": [
              "--text"
            ]
          },
          {
            "key": "auto",
            "flags": [
              "--auto"
            ],
            "action": "store_true"
          },
          {
            "key": "overwrite",
            "flags": [
              "--overwrite"
            ],
            "action": "store_true"
          },
          {
            "key": "all_missing",
            "flags": [
              "--all"
            ],
            "action": "store_true"
          }
        ],
        "children": [],
        "defaults": {
          "profile_name": null,
          "text": null,
          "auto": false,
          "overwrite": false,
          "all_missing": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "show",
        "aliases": [],
        "help": "Show profile details",
        "args": [
          {
            "key": "profile_name",
            "flags": []
          }
        ],
        "children": [],
        "defaults": {
          "profile_name": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "alias",
        "aliases": [],
        "help": "Manage wrapper scripts",
        "args": [
          {
            "key": "profile_name",
            "flags": []
          },
          {
            "key": "remove",
            "flags": [
              "--remove"
            ],
            "action": "store_true"
          },
          {
            "key": "alias_name",
            "flags": [
              "--name"
            ]
          }
        ],
        "children": [],
        "defaults": {
          "profile_name": null,
          "remove": false,
          "alias_name": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "rename",
        "aliases": [],
        "help": "Rename a profile ('default': sets a display name; id unchanged)",
        "args": [
          {
            "key": "old_name",
            "flags": []
          },
          {
            "key": "new_name",
            "flags": []
          }
        ],
        "children": [],
        "defaults": {
          "old_name": null,
          "new_name": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "purge-identity",
        "aliases": [],
        "help": "Retry a deleted profile's session/routing identity purge",
        "args": [
          {
            "key": "profile_name",
            "flags": []
          }
        ],
        "children": [],
        "defaults": {
          "profile_name": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "migrate-identity",
        "aliases": [],
        "help": "Retry a renamed profile's session/routing identity migration",
        "args": [
          {
            "key": "old_name",
            "flags": []
          },
          {
            "key": "new_name",
            "flags": []
          }
        ],
        "children": [],
        "defaults": {
          "old_name": null,
          "new_name": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "export",
        "aliases": [],
        "help": "Export a profile to archive",
        "args": [
          {
            "key": "profile_name",
            "flags": []
          },
          {
            "key": "output",
            "flags": [
              "-o",
              "--output"
            ]
          }
        ],
        "children": [],
        "defaults": {
          "profile_name": null,
          "output": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "import",
        "aliases": [],
        "help": "Import a profile from archive",
        "args": [
          {
            "key": "archive",
            "flags": []
          },
          {
            "key": "import_name",
            "flags": [
              "--name"
            ]
          }
        ],
        "children": [],
        "defaults": {
          "archive": null,
          "import_name": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "install",
        "aliases": [],
        "help": "Install a profile distribution from a git URL or local directory",
        "args": [
          {
            "key": "source",
            "flags": []
          },
          {
            "key": "install_name",
            "flags": [
              "--name"
            ]
          },
          {
            "key": "alias",
            "flags": [
              "--alias"
            ],
            "action": "store_true"
          },
          {
            "key": "force",
            "flags": [
              "--force"
            ],
            "action": "store_true"
          },
          {
            "key": "yes",
            "flags": [
              "-y",
              "--yes"
            ],
            "action": "store_true"
          }
        ],
        "children": [],
        "defaults": {
          "source": null,
          "install_name": null,
          "alias": false,
          "force": false,
          "yes": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "update",
        "aliases": [],
        "help": "Re-pull a distribution and apply updates (user data preserved)",
        "args": [
          {
            "key": "profile_name",
            "flags": []
          },
          {
            "key": "force_config",
            "flags": [
              "--force-config"
            ],
            "action": "store_true"
          },
          {
            "key": "yes",
            "flags": [
              "-y",
              "--yes"
            ],
            "action": "store_true"
          }
        ],
        "children": [],
        "defaults": {
          "profile_name": null,
          "force_config": false,
          "yes": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "info",
        "aliases": [],
        "help": "Show a profile's distribution manifest (version, requirements, source)",
        "args": [
          {
            "key": "profile_name",
            "flags": []
          }
        ],
        "children": [],
        "defaults": {
          "profile_name": null
        },
        "dest": "",
        "groups": []
      }
    ],
    "defaults": {},
    "dest": "profile_action",
    "groups": []
  }
]"###;

pub fn commands() -> &'static [Value] {
    static SCHEMA: OnceLock<Vec<Value>> = OnceLock::new();
    SCHEMA.get_or_init(|| {
        serde_json::from_str(SPEC).expect("invalid profile argument schema")
    })
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
