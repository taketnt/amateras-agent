//! CLI dispatch independent of task routing. The host owns archive transfer.
use super::kanban_db_boards::{normalize_board_slug, Boards, DEFAULT_BOARD};
use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fmt::Write;

pub trait Transfer {
    fn export_board(
        &mut self,
        slug: &str,
        output: &str,
        attachments: bool,
        logs: bool,
    ) -> Result<Value, String>;
    fn import_board(
        &mut self,
        archive: &str,
        as_slug: Option<&str>,
        activate: bool,
    ) -> Result<Value, String>;
}
pub fn board_task_counts(b: &Boards<'_>, slug: &str) -> BTreeMap<String, i64> {
    let read = || -> Option<BTreeMap<String, i64>> {
        let path = b.kanban_db_path(slug).ok()?;
        if !path.is_file() || path.is_symlink() {
            return None;
        }
        let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
        let mut st = db
            .prepare("SELECT status,COUNT(*) FROM tasks GROUP BY status")
            .ok()?;
        let rows = st
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
            .ok()?;
        rows.collect::<rusqlite::Result<_>>().ok()
    };
    read().unwrap_or_default()
}
fn counts_text(v: &Value) -> String {
    let mut items = v
        .as_object()
        .into_iter()
        .flatten()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>();
    items.sort();
    items.join(", ")
}
fn counted(b: &Boards<'_>, mut m: Value, current: &str) -> Value {
    let slug = m["slug"].as_str().unwrap_or_default();
    let counts = board_task_counts(b, slug);
    let active = slug == current;
    m["is_current"] = json!(active);
    m["total"] = json!(counts.values().sum::<i64>());
    m["counts"] = json!(counts);
    m
}
fn s(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn render(v: &Value) -> String {
    serde_json::to_string_pretty(v).unwrap_or_default()
}
pub fn dispatch_boards(
    b: &Boards<'_>,
    a: &Value,
    transfer: Option<&mut dyn Transfer>,
) -> Result<String, (i32, String)> {
    let action = a["boards_action"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or("list");
    let current = b.get_current_board();
    let raw = s(&a["slug"]);
    let as_json = a["json"] == true;
    let error = |msg: String| (1, format!("kanban boards {action}: {msg}"));
    let mut out = String::new();
    match action {
        "list" | "ls" => {
            let rows = b
                .list_boards(a["all"] == true)
                .map_err(error)?
                .into_iter()
                .map(|m| counted(b, m, &current))
                .collect::<Vec<_>>();
            if as_json {
                return Ok(render(&Value::Array(rows)));
            }
            let _ = writeln!(out, "    {:24}  {:28}  COUNTS", "SLUG", "NAME");
            for r in &rows {
                let name = format!(
                    "{}{}",
                    s(&r["name"]),
                    if r["archived"] == true {
                        " [archived]"
                    } else {
                        ""
                    }
                );
                let c = counts_text(&r["counts"]);
                let _ = writeln!(
                    out,
                    "{:2}  {:24}  {:28}  {}",
                    if r["is_current"] == true { "●" } else { " " },
                    s(&r["slug"]),
                    name,
                    if c.is_empty() { "(empty)" } else { &c }
                );
            }
            let _ = write!(out, "\nCurrent board: {current}");
            if rows.len() > 1 {
                out.push_str("\nSwitch boards with amateras kanban boards switch <slug>.");
            }
        }
        "show" | "current" => {
            let m = counted(b, b.read_board_metadata(&current).map_err(error)?, &current);
            let _ = writeln!(
                out,
                "Current board: {current}\n  Display name: {}",
                s(&m["name"])
            );
            if !s(&m["description"]).is_empty() {
                let _ = writeln!(out, "  Description:  {}", s(&m["description"]));
            }
            let _ = write!(
                out,
                "  DB path:      {}\n  Tasks:        {} total",
                s(&m["db_path"]),
                m["total"]
            );
            let c = counts_text(&m["counts"]);
            if !c.is_empty() {
                let _ = write!(out, " ({c})");
            }
        }
        "rm" | "remove" | "delete" => {
            let r = b
                .remove_board(raw, action != "delete" && a["delete"] != true)
                .map_err(error)?;
            let slug = s(&r["slug"]);
            out = if r["action"] == "archived" {
                format!("Board '{slug}' archived → {}\nRecover by moving the directory back to <root>/kanban/boards/<slug>/ and deleting the archived tombstone board.json left in its place.",s(&r["new_path"]))
            } else {
                format!("Board '{slug}' deleted.")
            };
        }
        "import" | "export" => {
            let host = transfer.ok_or_else(|| error("archive transfer unavailable".into()))?;
            if action == "export" {
                let slug = normalize_board_slug(if raw.is_empty() { &current } else { raw })
                    .map_err(error)?;
                let output = a["output"]
                    .as_str()
                    .filter(|x| !x.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("{slug}.tar.gz"));
                let r = host
                    .export_board(
                        &slug,
                        &output,
                        a["no_attachments"] != true,
                        a["include_logs"] == true,
                    )
                    .map_err(error)?;
                if as_json {
                    return Ok(render(&r));
                }
                out=format!("Exported board '{}' → {}\n  Size:        {} bytes\n  Tasks:       {}\n  Comments:    {}\n  Attachments: {}\nImport it with amateras kanban boards import <archive>.",s(&r["board"]),s(&r["archive"]),r["size"],r["counts"]["tasks"],r["counts"]["task_comments"],r["counts"]["attachment_files"]);
            } else {
                b.check_mutation().map_err(error)?;
                let r = host
                    .import_board(s(&a["archive"]), a["as_slug"].as_str(), a["switch"] == true)
                    .map_err(error)?;
                if as_json {
                    return Ok(render(&r));
                }
                let slug = s(&r["board"]);
                let _ = writeln!(out, "Imported board '{slug}' ({}).", s(&r["name"]));
                if r["renamed"] == true {
                    let _ = writeln!(
                        out,
                        "  Renamed from '{}' — that slug was taken.",
                        s(&r["requested_board"])
                    );
                }
                let _ = writeln!(
                    out,
                    "  Path:  {}\n  Tasks: {}",
                    s(&r["path"]),
                    r["counts"]["tasks"]
                );
                for warning in r["warnings"].as_array().into_iter().flatten() {
                    let _ = writeln!(out, "  Note:  {}", s(warning));
                }
                if r["activated"] == true {
                    let _ = write!(out, "  Active board is now '{slug}'.");
                } else {
                    let _ = write!(
                        out,
                        "  Switch to it with amateras kanban boards switch {slug}."
                    );
                }
            }
        }
        "create" | "new" | "switch" | "use" | "rename" | "set-default-workdir" => {
            let slug = normalize_board_slug(raw).map_err(|msg| (2, error(msg).1))?;
            if matches!(action, "create" | "new") {
                let existed = b.board_exists(&slug) && slug != DEFAULT_BOARD;
                let m=b.create_board(&slug,&json!({"name":a["name"],"description":a["description"],"icon":a["icon"],"color":a["color"],"default_workdir":a["default_workdir"]})).map_err(error)?;
                out = format!(
                    "Board '{slug}' {}.\n  Display name: {}\n  DB path:      {}",
                    if existed { "already exists" } else { "created" },
                    s(&m["name"]),
                    s(&m["db_path"])
                );
                if a["switch"] == true {
                    b.set_current_board(&slug).map_err(error)?;
                    let _ = write!(out, "\n  Switched to '{slug}'.");
                } else {
                    let _ = write!(
                        out,
                        "\n  Use amateras kanban boards switch {slug} to make it current."
                    );
                }
            } else if matches!(action, "switch" | "use") {
                b.set_current_board(&slug).map_err(error)?;
                out = format!("Active board is now '{slug}'.");
            } else {
                if !b.board_exists(&slug) {
                    return Err(error(format!("board '{slug}' does not exist")));
                }
                if action == "rename" {
                    let m = b
                        .write_board_metadata(&slug, &json!({"name":a["name"]}))
                        .map_err(error)?;
                    out = format!("Board '{slug}' renamed to '{}'.", s(&m["name"]));
                } else {
                    let m = b
                        .write_board_metadata(&slug, &json!({"default_workdir":a["path"]}))
                        .map_err(error)?;
                    out = match m["default_workdir"].as_str() {
                        Some(path) => format!("Board '{slug}' default workdir set to '{path}'."),
                        None => format!("Board '{slug}' default workdir cleared."),
                    };
                }
            }
        }
        _ => return Err((2, format!("kanban boards: unknown action '{action}'"))),
    }
    Ok(out)
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Meta {
        description,
        name => "",
    }
}

crate::native::inputs::required! {
    Counts {
        attachment_files,
        task_comments,
        tasks,
    }
    Meta {
        db_path,
        description,
        name,
        slug,
    }
    Res {
        action,
        activated,
        archive,
        board,
        counts,
        name,
        new_path,
        path,
        renamed,
        requested_board,
        size,
        slug,
        warnings,
    }
}

crate::native::inputs::checks! {
    Meta {
        has_description ["description"] truthy,
    }
}
