//! Model-facing contract only. The host supplies any implementation.
const DEFINITIONS: &str = r####"[
  [
    "skills",
    {
      "name": "skill_manage",
      "description": "Create, update or delete skills in one atomic batch. Create each skill before other operations on it.",
      "parameters": {
        "type": "object",
        "properties": {
          "operations": {
            "type": "array",
            "description": "Ordered ops (a single edit is a list of one); each names its target skill (lowercase, hyphens/underscores, max 64 chars). Each action is its own shape; another action's text slot is invalid.",
            "items": {
              "anyOf": [
                {
                  "type": "object",
                  "additionalProperties": false,
                  "properties": {
                    "name": {
                      "type": "string"
                    },
                    "action": {
                      "type": "string",
                      "enum": [
                        "create"
                      ]
                    },
                    "content": {
                      "type": "string",
                      "description": "Full SKILL.md text (YAML frontmatter + markdown body)."
                    },
                    "category": {
                      "type": "string",
                      "description": "Optional category subdir (e.g. 'devops')."
                    }
                  },
                  "required": [
                    "name",
                    "action",
                    "content"
                  ]
                },
                {
                  "type": "object",
                  "additionalProperties": false,
                  "properties": {
                    "name": {
                      "type": "string"
                    },
                    "action": {
                      "type": "string",
                      "enum": [
                        "patch"
                      ]
                    },
                    "old_string": {
                      "type": "string",
                      "description": "Text to find (same matching semantics as the patch tool)."
                    },
                    "new_string": {
                      "type": "string",
                      "description": "Replacement; empty string deletes the match."
                    },
                    "replace_all": {
                      "type": "boolean",
                      "description": "Replace all occurrences.",
                      "default": false
                    },
                    "file_path": {
                      "type": "string",
                      "description": "Optional supporting file (write_file's shape); default SKILL.md."
                    }
                  },
                  "required": [
                    "name",
                    "action",
                    "old_string",
                    "new_string"
                  ]
                },
                {
                  "type": "object",
                  "additionalProperties": false,
                  "properties": {
                    "name": {
                      "type": "string"
                    },
                    "action": {
                      "type": "string",
                      "enum": [
                        "patch"
                      ]
                    },
                    "content": {
                      "type": "string",
                      "description": "Full SKILL.md rewrite (REPLACES the whole file; last resort — read it via skill_view() first)."
                    }
                  },
                  "required": [
                    "name",
                    "action",
                    "content"
                  ]
                },
                {
                  "type": "object",
                  "additionalProperties": false,
                  "properties": {
                    "name": {
                      "type": "string"
                    },
                    "action": {
                      "type": "string",
                      "enum": [
                        "write_file"
                      ]
                    },
                    "file_path": {
                      "type": "string",
                      "description": "Path RELATIVE to the skill's own directory, e.g. 'references/api.md' — no leading slash, never absolute; first segment references/, templates/, scripts/, or assets/."
                    },
                    "file_content": {
                      "type": "string",
                      "description": "Full text of the supporting file."
                    }
                  },
                  "required": [
                    "name",
                    "action",
                    "file_path",
                    "file_content"
                  ]
                },
                {
                  "type": "object",
                  "additionalProperties": false,
                  "properties": {
                    "name": {
                      "type": "string"
                    },
                    "action": {
                      "type": "string",
                      "enum": [
                        "remove_file"
                      ]
                    },
                    "file_path": {
                      "type": "string",
                      "description": "Supporting file (write_file's shape)."
                    }
                  },
                  "required": [
                    "name",
                    "action",
                    "file_path"
                  ]
                },
                {
                  "type": "object",
                  "additionalProperties": false,
                  "properties": {
                    "name": {
                      "type": "string"
                    },
                    "action": {
                      "type": "string",
                      "enum": [
                        "delete"
                      ]
                    },
                    "absorbed_into": {
                      "type": "string",
                      "description": "Curator consolidation only: umbrella skill that absorbed this one (must exist)."
                    }
                  },
                  "required": [
                    "name",
                    "action"
                  ]
                }
              ]
            }
          }
        },
        "required": [
          "operations"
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
            name: "skill_manage",
            icon: "📝",
            compatibility: &[
                "action",
                "name",
                "content",
                "category",
                "file_path",
                "file_content",
                "old_string",
                "new_string",
                "replace_all",
                "absorbed_into",
            ],
            handler_checked: &[],
            result_limit: None,
            asynchronous: false,
        }],
    )
};

crate::hermes_cli::config::readers! {
    LoadConfig {
        skills_guard_agent_created ["skills", "guard_agent_created"],
    }
}

pub const ORDERED_ALLOWED_SUBDIRS: &[&str] = &["references", "templates", "scripts", "assets"];

crate::native::patterns::compiled!(VALID_NAME_PATTERN, r#"^[a-z0-9][a-z0-9._-]*$"#);

crate::native::patterns::compiled!(FRONTMATTER_END_PATTERN, r#"\n---\s*\n"#);

crate::native::inputs::fields! {
    Payload {
        action => "",
        name => "",
        replace_all => false,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        archived ["_archived"],
        success,
    }
}

pub const MAX_NAME_LENGTH: usize = 64;
pub const MAX_DESCRIPTION_LENGTH: usize = 1024;
pub const MAX_SKILL_CONTENT_CHARS: usize = 100_000;
pub const MAX_SKILL_FILE_BYTES: usize = 1_048_576;

crate::native::inputs::required! {
    Existing {
        path,
    }
    Found {
        path,
    }
    Parsed {
        description,
    }
    Record {
        id,
    }
    Result {
        skill_md,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Kw {
        session_id,
        task_id,
    }
}

crate::native::inputs::assign! {
    Result {
        set_cron_warning ["cron_warning"],
        set_lint_hint ["lint_hint"],
        set_lint_warnings ["lint_warnings"],
        set_note ["note"],
        set_system_prompt_preview ["system_prompt_preview"],
    }
}

crate::native::inputs::checks! {
    Result {
        has_success ["success"] truthy,
    }
}
