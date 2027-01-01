//! Model-facing contract and guarded local document writes for the authenticated editor.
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

use crate::{
    agent::skill_utils::{parse_frontmatter, read_skill_file, valid_identifier, SUPPORT},
    hermes_cli::skill_catalog::provenance::MARKER,
    tools::{
        skill_linter,
        skills_guard::{inspect, Finding},
        skills_hub_models::Files,
    },
    utils::files::{atomic_write, WriteOptions},
};
use serde_json::{json, Value};
use std::{
    fs,
    io::{self, Write},
    path::Path,
    sync::Mutex,
};
type DocumentResult<T> = std::result::Result<T, u16>;

pub fn valid_component(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME_LENGTH
        && name.as_bytes()[0].is_ascii_alphanumeric()
        && name.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'.' | b'_')
        })
}
fn location_component(s: &str) -> bool {
    valid_component(s)
        && !SUPPORT.contains(&s)
        && !matches!(s, "venv" | "node_modules" | "site-packages" | "__pycache__")
}

#[derive(Debug, PartialEq, Eq)]
pub struct SkillDocument {
    pub declared: String,
    pub description: String,
}
impl SkillDocument {
    pub fn parse(text: &str) -> DocumentResult<Self> {
        if text.chars().count() > MAX_SKILL_CONTENT_CHARS || text.contains('\0') {
            return Err(400);
        }
        let (meta, body) = parse_frontmatter(text).ok_or(400u16)?;
        let name = meta["name"]
            .as_str()
            .map(str::trim)
            .filter(|v| valid_identifier(v) && !v.contains('/'))
            .ok_or(400u16)?;
        let description = meta["description"].as_str().ok_or(400u16)?;
        if body.trim().is_empty() || description.chars().count() > MAX_DESCRIPTION_LENGTH {
            return Err(400);
        }
        Ok(Self {
            declared: name.into(),
            description: description.into(),
        })
    }
    pub fn check_budget(&self, limit: usize, previous: Option<&str>) -> DocumentResult<()> {
        if self.description.chars().count() <= limit {
            return Ok(());
        }
        if previous
            .and_then(parse_frontmatter)
            .is_some_and(|(v, _)| v["description"] == self.description)
        {
            return Ok(());
        }
        Err(400)
    }
}
fn presence(path: &Path) -> DocumentResult<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err(500),
    }
}
fn directory(path: &Path) -> DocumentResult<()> {
    if !path.is_absolute()
        || path.parent().is_none()
        || path.canonicalize().as_deref().ok() != Some(path)
        || !path.is_dir()
    {
        return Err(400);
    }
    Ok(())
}
fn ensure_folder(path: &Path) -> DocumentResult<bool> {
    if presence(path)? {
        directory(path)?;
        return Ok(false);
    }
    directory(path.parent().ok_or(400u16)?)?;
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path).map_err(|_| 400u16)?;
    directory(path)?;
    Ok(true)
}
fn inspect_text(text: &str) -> DocumentResult<Vec<Finding>> {
    let files = Files::from([("SKILL.md".into(), text.as_bytes().to_vec())]);
    inspect(&files).map_err(|_| 400)
}
fn publish(dir: &Path, previous: Option<&str>, text: &str) -> DocumentResult<()> {
    let path = dir.join("SKILL.md");
    let validate = || {
        directory(dir)?;
        if presence(&dir.join(MARKER))? {
            return Err(409u16);
        }
        match previous {
            Some(old) if read_skill_file(&path).ok().as_deref() != Some(old) => Err(409),
            None if presence(&path)? => Err(409),
            _ => Ok(()),
        }
    };
    validate()?;
    let check = || validate().map_err(|_| io::ErrorKind::WouldBlock.into());
    atomic_write(
        &path,
        &WriteOptions {
            preserve_mode: true,
            create_mode: Some(0o644),
            before_replace: Some(&check),
            ..Default::default()
        },
        |file| file.write_all(text.as_bytes()),
    )
    .map_err(|e| {
        if e.kind() == io::ErrorKind::WouldBlock {
            409
        } else {
            500
        }
    })
}

/// The caller resolves the target from its trusted catalog and checks provider ownership.
/// Only the authenticated editor may override an agent edit lock.
pub(crate) enum EditorTarget<'a> {
    Create {
        root: &'a Path,
        category: Option<&'a str>,
        local: &'a Path,
    },
    Edit(&'a Path),
}
pub(crate) fn save_document(
    target: EditorTarget<'_>,
    name: &str,
    text: &str,
    limit: usize,
) -> DocumentResult<Value> {
    static WRITES: Mutex<()> = Mutex::new(());
    let _guard = WRITES.lock().map_err(|_| 503u16)?;
    let document = SkillDocument::parse(text)?;
    let findings = inspect_text(text)?;
    let description: String = document.description.chars().take(120).collect();
    let mut result = json!({"success":true,"_change":{"description":description}});
    match target {
        EditorTarget::Create {
            root,
            category,
            local,
        } => {
            let category = category.map(str::trim).filter(|s| !s.is_empty());
            if !location_component(name)
                || category.is_some_and(|s| !location_component(s))
                || !findings.is_empty()
            {
                return Err(400);
            }
            document.check_budget(limit, None)?;
            ensure_folder(root)?;
            let parent = category
                .map(|v| root.join(v))
                .unwrap_or_else(|| root.to_owned());
            if let Some(cat) = category {
                ensure_folder(&parent)?;
                if presence(&parent.join("SKILL.md"))? || presence(&parent.join(MARKER))? {
                    return Err(409);
                }
                result["category"] = cat.into()
            }
            let dir = parent.join(name);
            let created = ensure_folder(&dir)?;
            if !created && fs::read_dir(&dir).map_err(|_| 400u16)?.next().is_some() {
                return Err(400);
            }
            if let Err(e) = publish(&dir, None, text) {
                if created {
                    let _ = fs::remove_dir(&dir);
                }
                return Err(e);
            }
            result["path"] = json!(dir.strip_prefix(local).unwrap_or(&dir));
            result["skill_md"] = json!(dir.join("SKILL.md"));
            result["message"] = format!("Skill '{name}' created.").into();
            let warnings =
                skill_linter::lint_content(name, text, limit).unwrap_or_else(|e| vec![e]);
            if !warnings.is_empty() {
                result["lint_warnings"] = json!(warnings)
            }
        }
        EditorTarget::Edit(dir) => {
            directory(dir)?;
            let old = read_skill_file(&dir.join("SKILL.md")).map_err(|_| 404u16)?;
            document.check_budget(limit, Some(&old))?;
            // Inspect the candidate before publishing it. No blocked content is ever visible.
            if !findings.is_empty() {
                return Err(400);
            }
            publish(dir, Some(&old), text)?;
            result["message"] = format!("Skill '{name}' updated (full rewrite).").into();
            result["path"] = json!(dir);
            if document.description.chars().count() > limit {
                result["system_prompt_preview"] =
                    crate::agent::skill_utils::clip_skill_description(&document.description, limit)
                        .into()
            }
        }
    }
    Ok(result)
}
