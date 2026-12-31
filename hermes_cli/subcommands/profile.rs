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
            "flags": [],
            "help": "Profile name (or 'default')"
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
            "flags": [],
            "help": "Profile name (lowercase, alphanumeric)"
          },
          {
            "key": "clone",
            "flags": [
              "--clone"
            ],
            "action": "store_true",
            "help": "Copy config.yaml, .env, SOUL.md, and skills from active profile (messaging bot tokens/allowlists are left behind; see --clone-channels)"
          },
          {
            "key": "clone_all",
            "flags": [
              "--clone-all"
            ],
            "action": "store_true",
            "help": "Full copy of active profile (all state, excluding per-profile history and messaging channels)"
          },
          {
            "key": "clone_from",
            "flags": [
              "--clone-from"
            ],
            "help": "Source profile to clone from; implies --clone unless --clone-all is set"
          },
          {
            "key": "clone_channels",
            "flags": [
              "--clone-channels"
            ],
            "action": "store_true",
            "help": "Also copy the source's messaging channels (bot tokens, allowlists, platform sections). Two profiles holding one bot token collide; refused when the source is served by a live multiplexed gateway."
          },
          {
            "key": "sync_imports",
            "flags": [
              "--sync-imports"
            ],
            "action": "store_true",
            "help": "With --clone/--clone-from: also carry over the `amateras import-agent` sync manifest so the new profile stays registered against the same Claude Code / Codex trees (`amateras -p <name> import-agent --sync`). Never syncs config from the source profile."
          },
          {
            "key": "no_alias",
            "flags": [
              "--no-alias"
            ],
            "action": "store_true",
            "help": "Skip wrapper script creation"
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
            "action": "store_true",
            "help": "Copy no API keys, logins or model from the launch profile (run `<name> setup` afterwards; not with --clone*, which copies the source's keys). The default profile's logins stay readable for any provider the new profile has not signed in to."
          },
          {
            "key": "no_skills",
            "flags": [
              "--no-skills"
            ],
            "action": "store_true",
            "help": "Create an empty profile with no bundled skills (opts out of `amateras update` skill sync)"
          },
          {
            "key": "description",
            "flags": [
              "--description"
            ],
            "help": "One- or two-sentence description of what this profile is good at. Used by the kanban decomposer to route tasks based on role instead of profile name alone. Skip and add later via `amateras profile describe`."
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
            "flags": [],
            "help": "Profile to delete"
          },
          {
            "key": "yes",
            "flags": [
              "-y",
              "--yes"
            ],
            "action": "store_true",
            "help": "Skip confirmation prompt"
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
            "n": "?",
            "help": "Profile to describe (omit + use --all --auto to sweep)"
          },
          {
            "key": "text",
            "flags": [
              "--text"
            ],
            "help": "Set description to this exact text (overwrites any existing description)"
          },
          {
            "key": "auto",
            "flags": [
              "--auto"
            ],
            "action": "store_true",
            "help": "Auto-generate description via the auxiliary LLM (uses auxiliary.profile_describer)"
          },
          {
            "key": "overwrite",
            "flags": [
              "--overwrite"
            ],
            "action": "store_true",
            "help": "With --auto, replace user-authored descriptions too (default: only fill in missing or previously-auto descriptions)"
          },
          {
            "key": "all_missing",
            "flags": [
              "--all"
            ],
            "action": "store_true",
            "help": "With --auto, run on every profile missing a description"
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
            "flags": [],
            "help": "Profile to show"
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
            "flags": [],
            "help": "Profile name"
          },
          {
            "key": "remove",
            "flags": [
              "--remove"
            ],
            "action": "store_true",
            "help": "Remove the wrapper script"
          },
          {
            "key": "alias_name",
            "flags": [
              "--name"
            ],
            "help": "Custom alias name (default: profile name)"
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
            "flags": [],
            "help": "Current profile name"
          },
          {
            "key": "new_name",
            "flags": [],
            "help": "New profile name (for 'default': a display name — the canonical id stays 'default')"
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
            "flags": [],
            "help": "Deleted profile name"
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
            "flags": [],
            "help": "Profile name before the rename"
          },
          {
            "key": "new_name",
            "flags": [],
            "help": "Profile name after the rename"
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
            "flags": [],
            "help": "Profile to export"
          },
          {
            "key": "output",
            "flags": [
              "-o",
              "--output"
            ],
            "help": "Output file (default: a managed profile-exports/<name>-<timestamp>.tar.gz under the default Amateras home)"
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
            "flags": [],
            "help": "Path to .tar.gz archive"
          },
          {
            "key": "import_name",
            "flags": [
              "--name"
            ],
            "help": "Profile name (default: inferred from archive)"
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
            "flags": [],
            "help": "Distribution source (git URL or local directory)"
          },
          {
            "key": "install_name",
            "flags": [
              "--name"
            ],
            "help": "Override profile name (default: read from manifest)"
          },
          {
            "key": "alias",
            "flags": [
              "--alias"
            ],
            "action": "store_true",
            "help": "Create a shell wrapper alias for the installed profile"
          },
          {
            "key": "force",
            "flags": [
              "--force"
            ],
            "action": "store_true",
            "help": "Overwrite an existing profile of the same name (user data preserved)"
          },
          {
            "key": "yes",
            "flags": [
              "-y",
              "--yes"
            ],
            "action": "store_true",
            "help": "Skip manifest preview confirmation"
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
            "flags": [],
            "help": "Profile to update"
          },
          {
            "key": "force_config",
            "flags": [
              "--force-config"
            ],
            "action": "store_true",
            "help": "Also overwrite config.yaml (normally preserved to keep user overrides)"
          },
          {
            "key": "yes",
            "flags": [
              "-y",
              "--yes"
            ],
            "action": "store_true",
            "help": "Skip confirmation"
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
            "flags": [],
            "help": "Profile to inspect"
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
    SCHEMA.get_or_init(|| serde_json::from_str(SPEC).expect("invalid profile argument schema"))
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
