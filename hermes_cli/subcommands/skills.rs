//! skills argument definitions. Execution belongs to the registered handler.
use serde_json::Value;
use std::sync::OnceLock;

const SPEC: &str = r###"[
  {
    "name": "skills",
    "aliases": [],
    "help": "Search, install, configure, and manage skills",
    "args": [],
    "children": [
      {
        "name": "trust",
        "aliases": [],
        "help": "Trust a project so its repo-local skills (./.amateras/skills, ./.agents/skills) load",
        "args": [
          {
            "key": "path",
            "flags": [],
            "n": "?",
            "help": "Project root to trust (default: enclosing git checkout of cwd)"
          }
        ],
        "children": [],
        "defaults": {
          "path": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "untrust",
        "aliases": [],
        "help": "Revoke project-skill trust for a repo",
        "args": [
          {
            "key": "path",
            "flags": [],
            "n": "?",
            "help": "Project root to untrust (default: enclosing git checkout of cwd)"
          }
        ],
        "children": [],
        "defaults": {
          "path": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "browse",
        "aliases": [],
        "help": "Browse all available skills (paginated)",
        "args": [
          {
            "key": "page",
            "flags": [
              "--page"
            ],
            "type": "int",
            "help": "Page number (default: 1)"
          },
          {
            "key": "size",
            "flags": [
              "--size"
            ],
            "type": "int",
            "help": "Results per page (default: 20)"
          },
          {
            "key": "source",
            "flags": [
              "--source"
            ],
            "choices": [
              "all",
              "official",
              "skills-sh",
              "skills.sh",
              "well-known",
              "github",
              "clawhub",
              "lobehub",
              "browse-sh",
              "nvidia",
              "openai",
              "anthropic",
              "huggingface",
              "voltagent",
              "gstack",
              "minimax"
            ],
            "help": "Filter by source or provider (e.g. nvidia, openai) (default: all). skills-sh and clawhub are no longer searched"
          }
        ],
        "children": [],
        "defaults": {
          "page": 1,
          "size": 20,
          "source": "all"
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "search",
        "aliases": [],
        "help": "Search skill registries",
        "args": [
          {
            "key": "query",
            "flags": [],
            "help": "Search query"
          },
          {
            "key": "source",
            "flags": [
              "--source"
            ],
            "choices": [
              "all",
              "official",
              "skills-sh",
              "skills.sh",
              "well-known",
              "github",
              "clawhub",
              "lobehub",
              "browse-sh",
              "nvidia",
              "openai",
              "anthropic",
              "huggingface",
              "voltagent",
              "gstack",
              "minimax"
            ],
            "help": "Filter by source or provider (e.g. nvidia, openai). skills-sh and clawhub are no longer searched"
          },
          {
            "key": "limit",
            "flags": [
              "--limit"
            ],
            "type": "int",
            "help": "Max results"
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
          "query": null,
          "source": "all",
          "limit": 25,
          "json": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "install",
        "aliases": [],
        "help": "Install a skill",
        "args": [
          {
            "key": "identifier",
            "flags": [],
            "help": "Skill identifier (e.g. openai/skills/skill-creator) or a direct HTTP(S) URL to a SKILL.md file"
          },
          {
            "key": "category",
            "flags": [
              "--category"
            ],
            "help": "Category folder to install into"
          },
          {
            "key": "name",
            "flags": [
              "--name"
            ],
            "help": "Override the skill name (useful when installing from a URL whose SKILL.md has no `name:` frontmatter)"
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
              "--yes",
              "-y"
            ],
            "action": "store_true"
          }
        ],
        "children": [],
        "defaults": {
          "identifier": null,
          "category": "",
          "name": "",
          "force": false,
          "yes": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "inspect",
        "aliases": [],
        "help": "Preview a skill without installing",
        "args": [
          {
            "key": "identifier",
            "flags": [],
            "help": "Skill identifier"
          }
        ],
        "children": [],
        "defaults": {
          "identifier": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "list",
        "aliases": [],
        "help": "List installed skills",
        "args": [
          {
            "key": "source",
            "flags": [
              "--source"
            ],
            "choices": [
              "all",
              "hub",
              "builtin",
              "local"
            ]
          },
          {
            "key": "enabled_only",
            "flags": [
              "--enabled-only"
            ],
            "action": "store_true"
          }
        ],
        "children": [],
        "defaults": {
          "source": "all",
          "enabled_only": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "check",
        "aliases": [],
        "help": "Check installed hub skills for updates",
        "args": [
          {
            "key": "name",
            "flags": [],
            "n": "?",
            "help": "Specific skill to check (default: all)"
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
        "name": "update",
        "aliases": [],
        "help": "Update installed hub skills",
        "args": [
          {
            "key": "name",
            "flags": [],
            "n": "?",
            "help": "Specific skill to update (default: all outdated skills)"
          },
          {
            "key": "force",
            "flags": [
              "--force"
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
        "name": "audit",
        "aliases": [],
        "help": "Re-scan installed hub skills",
        "args": [
          {
            "key": "name",
            "flags": [],
            "n": "?",
            "help": "Specific skill to audit (default: all)"
          },
          {
            "key": "deep",
            "flags": [
              "--deep"
            ],
            "action": "store_true"
          }
        ],
        "children": [],
        "defaults": {
          "name": null,
          "deep": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "uninstall",
        "aliases": [],
        "help": "Remove a hub-installed skill",
        "args": [
          {
            "key": "name",
            "flags": [],
            "help": "Skill name to remove"
          },
          {
            "key": "yes",
            "flags": [
              "--yes",
              "-y"
            ],
            "action": "store_true"
          }
        ],
        "children": [],
        "defaults": {
          "name": null,
          "yes": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "reset",
        "aliases": [],
        "help": "Reset a bundled skill — clears 'user-modified' tracking so updates work again",
        "args": [
          {
            "key": "name",
            "flags": [],
            "help": "Skill name to reset (e.g. himalaya)"
          },
          {
            "key": "restore",
            "flags": [
              "--restore"
            ],
            "action": "store_true"
          },
          {
            "key": "yes",
            "flags": [
              "--yes",
              "-y"
            ],
            "action": "store_true"
          }
        ],
        "children": [],
        "defaults": {
          "name": null,
          "restore": false,
          "yes": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "list-modified",
        "aliases": [],
        "help": "List bundled skills you've edited (which `amateras update` keeps)",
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
        "name": "diff",
        "aliases": [],
        "help": "Show how your copy of a bundled skill differs from the stock version",
        "args": [
          {
            "key": "name",
            "flags": [],
            "help": "Skill name to diff (e.g. himalaya)"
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
        "name": "opt-out",
        "aliases": [],
        "help": "Stop bundled skills from being seeded into this profile",
        "args": [
          {
            "key": "remove",
            "flags": [
              "--remove"
            ],
            "action": "store_true"
          },
          {
            "key": "yes",
            "flags": [
              "--yes",
              "-y"
            ],
            "action": "store_true"
          }
        ],
        "children": [],
        "defaults": {
          "remove": false,
          "yes": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "opt-in",
        "aliases": [],
        "help": "Re-enable bundled-skill seeding (undo opt-out)",
        "args": [
          {
            "key": "sync",
            "flags": [
              "--sync"
            ],
            "action": "store_true"
          }
        ],
        "children": [],
        "defaults": {
          "sync": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "repair-official",
        "aliases": [],
        "help": "Backfill or restore official optional skills from repo source",
        "args": [
          {
            "key": "name",
            "flags": [],
            "help": "Official optional skill folder/frontmatter name, or 'all'"
          },
          {
            "key": "restore",
            "flags": [
              "--restore"
            ],
            "action": "store_true"
          },
          {
            "key": "yes",
            "flags": [
              "--yes",
              "-y"
            ],
            "action": "store_true"
          }
        ],
        "children": [],
        "defaults": {
          "name": null,
          "restore": false,
          "yes": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "publish",
        "aliases": [],
        "help": "Publish a skill to a registry",
        "args": [
          {
            "key": "skill_path",
            "flags": [],
            "help": "Path to skill directory"
          },
          {
            "key": "to",
            "flags": [
              "--to"
            ],
            "choices": [
              "github",
              "clawhub"
            ],
            "help": "Target registry"
          },
          {
            "key": "repo",
            "flags": [
              "--repo"
            ],
            "help": "Target GitHub repo (e.g. openai/skills)"
          }
        ],
        "children": [],
        "defaults": {
          "skill_path": null,
          "to": "github",
          "repo": ""
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "snapshot",
        "aliases": [],
        "help": "Export/import skill configurations",
        "args": [],
        "children": [
          {
            "name": "export",
            "aliases": [],
            "help": "Export installed skills to a file",
            "args": [
              {
                "key": "output",
                "flags": [],
                "help": "Output JSON file path (use - for stdout)"
              }
            ],
            "children": [],
            "defaults": {
              "output": null
            },
            "dest": "",
            "groups": []
          },
          {
            "name": "import",
            "aliases": [],
            "help": "Import and install skills from a file",
            "args": [
              {
                "key": "input",
                "flags": [],
                "help": "Input JSON file path"
              },
              {
                "key": "force",
                "flags": [
                  "--force"
                ],
                "action": "store_true"
              }
            ],
            "children": [],
            "defaults": {
              "input": null,
              "force": false
            },
            "dest": "",
            "groups": []
          }
        ],
        "defaults": {},
        "dest": "snapshot_action",
        "groups": []
      },
      {
        "name": "tap",
        "aliases": [],
        "help": "Manage skill sources",
        "args": [],
        "children": [
          {
            "name": "list",
            "aliases": [],
            "help": "List configured taps",
            "args": [],
            "children": [],
            "defaults": {},
            "dest": "",
            "groups": []
          },
          {
            "name": "add",
            "aliases": [],
            "help": "Add a GitHub repo as skill source",
            "args": [
              {
                "key": "repo",
                "flags": [],
                "help": "GitHub repo (e.g. owner/repo)"
              }
            ],
            "children": [],
            "defaults": {
              "repo": null
            },
            "dest": "",
            "groups": []
          },
          {
            "name": "remove",
            "aliases": [],
            "help": "Remove a tap",
            "args": [
              {
                "key": "name",
                "flags": [],
                "help": "Tap name to remove"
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
        "dest": "tap_action",
        "groups": []
      },
      {
        "name": "config",
        "aliases": [],
        "help": "Interactive skill configuration — enable/disable individual skills",
        "args": [],
        "children": [],
        "defaults": {},
        "dest": "",
        "groups": []
      }
    ],
    "defaults": {},
    "dest": "skills_action",
    "groups": []
  }
]"###;

pub fn commands() -> &'static [Value] {
    static SCHEMA: OnceLock<Vec<Value>> = OnceLock::new();
    SCHEMA.get_or_init(|| serde_json::from_str(SPEC).expect("invalid skills argument schema"))
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
