//! Profile-local projects. The host supplies task context and the workspace callback.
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

use crate::hermes_cli::projects_db as projects;
use rusqlite::Connection;
use serde_json::{json, Value};

#[derive(Default, Clone, Copy)]
pub struct ProjectCall<'a> {
    pub task_id: Option<&'a str>,
    pub overrides: Option<&'a Value>,
    pub policy: Option<&'a Value>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum WorkspaceMove {
    Moved,
    Pending,
    Unowned,
    Failed(String),
}
pub type MoveWorkspace<'a> = dyn FnMut(&str, &str, &str) -> WorkspaceMove + 'a;

fn primary(row: &Value) -> Option<&str> {
    let folders = row["folders"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    row["primary_path"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| {
            folders
                .iter()
                .find(|f| f["is_primary"] == true)
                .or_else(|| folders.first())?["path"]
                .as_str()
        })
}
fn summary(row: &Value) -> Value {
    json!({"id":row["id"],"name":row["name"],"slug":row["slug"],"primary_path":primary(row)})
}
fn failure(message: &str) -> Value {
    json!({"success":false,"error":message})
}
fn active(db: &Connection, call: ProjectCall<'_>) -> rusqlite::Result<Option<String>> {
    if call.task_id.is_none_or(str::is_empty) {
        return projects::get_active_id(db);
    }
    let path = if let Some(v) = call.overrides.filter(|v| v.get("cwd_source").is_some()) {
        if v["cwd_source"] == "session" {
            &v["cwd"]
        } else {
            &v["host_workspace"]
        }
    } else if let Some(p) = call
        .policy
        .filter(|p| matches!(p["source"].as_str(), Some("gui" | "tui")))
    {
        &p["cwd"]
    } else {
        return projects::get_active_id(db);
    };
    let Some(cwd) = path.as_str().filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    Ok(projects::project_for_path(db, cwd, false)?
        .and_then(|p| p["id"].as_str().map(str::to_owned)))
}
fn create(db: &mut Connection, name: &str, path: &str) -> rusqlite::Result<Value> {
    if name.is_empty() {
        return Ok(failure("name is required"));
    }
    let existing = || {
        if path.is_empty() {
            Ok(None)
        } else {
            projects::find_by_primary_path(db, path, false)
        }
    };
    let row = if let Some(p) = existing()? {
        Some(p)
    } else {
        let folders = if path.is_empty() { vec![] } else { vec![path] };
        match projects::create_project(db, &json!({"name":name,"folders":folders})) {
            Ok(id) => projects::lookup(db, &id)?,
            Err(e) if !path.is_empty() => {
                // Another tab can create the same primary folder between lookup and insert.
                if let Some(p) = projects::find_by_primary_path(db, path, false)? {
                    Some(p)
                } else {
                    return Err(e);
                }
            }
            Err(e) => return Err(e),
        }
    };
    let Some(row) = row else {
        return Ok(failure("project vanished after create"));
    };
    let mut result = summary(&row);
    result["success"] = json!(true);
    Ok(result)
}
fn switch(
    db: &mut Connection,
    name: &str,
    task: Option<&str>,
    callback: Option<&mut MoveWorkspace<'_>>,
) -> rusqlite::Result<Value> {
    let rows = projects::list_projects(db, true)?;
    let lower = name.to_lowercase();
    let row = rows
        .iter()
        .find(|p| ["id", "slug", "name"].iter().any(|k| p[*k] == name))
        .or_else(|| {
            rows.iter().find(|p| {
                ["slug", "name"]
                    .iter()
                    .any(|k| p[*k].as_str().is_some_and(|v| v.to_lowercase() == lower))
            })
        });
    let Some(row) = row.filter(|_| !name.is_empty()) else {
        return Ok(failure(&format!("no project matching '{name}'")));
    };
    let mut result = summary(row);
    result["success"] = json!(true);
    let reason = match (primary(row), task.filter(|s| !s.is_empty()), callback) {
        (None, _, _) => "project has no folder".to_owned(),
        (_, None, _) => "no calling session".to_owned(),
        (_, _, None) => {
            "no live GUI session to move (CLI/messaging): only the active project changed"
                .to_owned()
        }
        (Some(path), Some(task), Some(cb)) => {
            match cb(task, path, row["name"].as_str().unwrap_or_default()) {
                WorkspaceMove::Moved => {
                    result["moved"] = json!(true);
                    return Ok(result);
                }
                WorkspaceMove::Pending => {
                    result["moved"] = json!("pending");
                    result["note"]=json!(format!("This chat moves to {path} when this turn ends; commands in this turn still run in the current folder. If the folder is gone by then, the chat stays put."));
                    return Ok(result);
                }
                WorkspaceMove::Unowned => "no live GUI session owns this task".to_owned(),
                WorkspaceMove::Failed(e) => format!("workspace move failed: {e}"),
            }
        }
    };
    projects::set_active(
        db,
        Some(row["id"].as_str().ok_or(rusqlite::Error::InvalidQuery)?),
    )?;
    result["moved"] = json!(false);
    result["not_moved_reason"] = json!(reason);
    Ok(result)
}
/// Use the authorized profile's connection. No task, cwd or callback is taken
/// from model-generated arguments.
pub fn handle_project(
    db: &mut Connection,
    args: &Value,
    call: ProjectCall<'_>,
    callback: Option<&mut MoveWorkspace<'_>>,
) -> Value {
    let text = |k: &str| args[k].as_str().unwrap_or_default().trim();
    let result = match text("action") {
        "list" => active(db, call).and_then(|id| {
            let rows = projects::list_projects(db, false)?
                .iter()
                .map(|p| {
                    let mut item = summary(p);
                    item["active"] = json!(p["id"].as_str() == id.as_deref());
                    item
                })
                .collect::<Vec<_>>();
            Ok(json!({"active_id":id,"projects":rows}))
        }),
        "create" => create(db, text("name"), text("path")),
        "switch" => switch(db, text("name"), call.task_id, callback),
        _ => return failure("action must be one of: create, switch, list."),
    };
    result.unwrap_or_else(|_| failure("project storage unavailable"))
}
