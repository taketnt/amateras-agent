//! Profile-scoped multi-folder projects and optional board bindings.
use super::{
    kanban_db_boards::{normalize_board_slug, Boards},
    kanban_db_connect::delegated_child,
    projects_db as pdb,
};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::{
    fmt::Write,
    path::{Path, PathBuf},
};

type Failure = (i32, String);
type Output = Result<String, Failure>;
const USAGE: &str = "Usage: amateras project <action> [options]

Manage named workspaces spanning multiple folders or repositories.
A project can be selected by id or slug. A board binding uses the primary repository.

  create NAME [FOLDERS...] [--slug SLUG] [--primary PATH] [--description TEXT]
         [--icon ICON] [--color COLOR] [--board SLUG] [--use]
  list | ls [--all]
  show PROJECT
  add-folder PROJECT PATH [--label LABEL] [--primary]
  remove-folder PROJECT PATH
  rename PROJECT NAME
  set-primary PROJECT PATH
  use [PROJECT]             Omit the project to clear the active selection
  archive PROJECT
  restore PROJECT
  bind-board PROJECT [SLUG] Omit the board to unbind";
fn error(message: impl std::fmt::Display) -> Failure {
    (1, format!("project: {message}"))
}
fn usage(message: impl std::fmt::Display) -> Failure {
    (2, format!("project: {message}"))
}
fn db_error(e: rusqlite::Error) -> Failure {
    match e {
        rusqlite::Error::InvalidParameterName(message) => usage(message),
        rusqlite::Error::ToSqlConversionFailure(source)
            if source
                .downcast_ref::<std::io::Error>()
                .is_some_and(|e| e.kind() == std::io::ErrorKind::InvalidInput) =>
        {
            usage(source)
        }
        rusqlite::Error::SqliteFailure(ref f, _)
            if f.code == rusqlite::ErrorCode::ConstraintViolation =>
        {
            usage(e)
        }
        _ => error(e),
    }
}
struct Command<'a> {
    action: &'a str,
    positional: Vec<&'a str>,
    options: Value,
}
fn parse<'a>(words: &[&'a str]) -> Result<Option<Command<'a>>, Failure> {
    let Some((&action, tail)) = words.split_first() else {
        return Ok(None);
    };
    let (min, max) = match action {
        "-h" | "--help" => return Ok(None),
        "create" => (1, usize::MAX),
        "list" | "ls" => (0, 0),
        "show" | "archive" | "restore" => (1, 1),
        "add-folder" | "remove-folder" | "rename" | "set-primary" => (2, 2),
        "use" => (0, 1),
        "bind-board" => (1, 2),
        _ => return Err(usage(format!("unknown project action: {action}"))),
    };
    let mut positional = Vec::new();
    let mut options = json!({});
    let mut literal = false;
    let mut iter = tail.iter().copied();
    while let Some(word) = iter.next() {
        if literal || word == "-" || !word.starts_with('-') {
            positional.push(word);
            continue;
        }
        if word == "--" {
            literal = true;
            continue;
        }
        if matches!(word, "-h" | "--help") {
            return Ok(None);
        }
        let (flag, attached) = word
            .split_once('=')
            .map_or((word, None), |(k, v)| (k, Some(v)));
        let (key, takes_value) = match (action, flag) {
            ("create", "--slug" | "--description" | "--icon" | "--color") => (&flag[2..], true),
            ("create", "--board") => ("board_slug", true),
            ("create", "--primary") => ("primary_path", true),
            ("create", "--use") => ("use", false),
            ("list" | "ls", "--all") => ("include_archived", false),
            ("add-folder", "--label") => ("label", true),
            ("add-folder", "--primary") => ("primary", false),
            _ => return Err(usage(format!("unknown option for {action}: {flag}"))),
        };
        if takes_value {
            let v = attached
                .or_else(|| iter.next().filter(|v| *v == "-" || !v.starts_with('-')))
                .ok_or_else(|| usage(format!("{flag} requires a value")))?;
            options[key] = json!(v);
        } else {
            if attached.is_some() {
                return Err(usage(format!("{flag} takes no value")));
            }
            options[key] = json!(true);
        }
    }
    if positional.len() < min || positional.len() > max {
        return Err(usage(format!("invalid arguments for {action}\n{USAGE}")));
    }
    Ok(Some(Command {
        action,
        positional,
        options,
    }))
}
fn text<'a>(p: &'a Value, key: &str) -> &'a str {
    p[key].as_str().unwrap_or_default()
}
fn folders(p: &Value) -> &[Value] {
    p["folders"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
}
fn archived(p: &Value) -> &'static str {
    if p["archived"] == true || p["archived"] == 1 {
        " (archived)"
    } else {
        ""
    }
}
fn print_project(p: &Value) -> String {
    let mut out = format!(
        "{}  [{}]{}\n  name:    {}",
        text(p, "slug"),
        text(p, "id"),
        archived(p),
        text(p, "name")
    );
    for (label, key) in [
        ("about", "description"),
        ("board", "board_slug"),
        ("primary", "primary_path"),
    ] {
        if !text(p, key).is_empty() {
            let _ = write!(out, "\n  {:9}{}", format!("{label}:"), text(p, key));
        }
    }
    if !folders(p).is_empty() {
        out.push_str("\n  folders:");
        for f in folders(p) {
            let star = if f["is_primary"] == true || f["is_primary"] == 1 {
                " *"
            } else {
                "  "
            };
            let _ = write!(out, "\n   {star} {}", text(f, "path"));
            if !text(f, "label").is_empty() {
                let _ = write!(out, " ({})", text(f, "label"));
            }
        }
    }
    out
}
fn board_workdir(home: &Path, board: &str, primary: &str) {
    if primary.is_empty() || !home.is_absolute() {
        return;
    }
    let Ok(slug) = normalize_board_slug(board) else {
        return;
    };
    let boards = Boards {
        home,
        delegated_child: delegated_child(),
        current_override: None,
    };
    if boards.check_mutation().is_ok() && boards.board_exists(&slug) {
        let _ = boards.write_board_metadata(&slug, &json!({"default_workdir":primary}));
    }
}

fn dispatch(db: &mut Connection, board_home: &Path, cmd: Command<'_>) -> Output {
    let Command {
        action,
        positional: p,
        mut options,
    } = cmd;
    match action {
        "create" => {
            let activate = options["use"] == true;
            if let Some(map) = options.as_object_mut() {
                map.remove("use");
            }
            options["name"] = json!(p[0]);
            options["folders"] = json!(&p[1..]);
            let id = pdb::create_project(db, &options).map_err(db_error)?;
            if activate {
                pdb::set_active(db, Some(&id)).map_err(db_error)?;
            }
            let project = pdb::lookup(db, &id)
                .map_err(db_error)?
                .ok_or_else(|| usage("vanished after create"))?;
            return Ok(format!(
                "Created project {} ({id})\n{}",
                text(&project, "slug"),
                print_project(&project)
            ));
        }
        "list" | "ls" => {
            let active = pdb::get_active_id(db).map_err(db_error)?;
            let rows =
                pdb::list_projects(db, options["include_archived"] == true).map_err(db_error)?;
            if rows.is_empty() {
                return Ok(
                    "No projects yet. Create one with \x60amateras project create <name>\x60."
                        .into(),
                );
            }
            return Ok(rows
                .iter()
                .map(|row| {
                    let star = if active.as_deref() == Some(text(row, "id")) {
                        "*"
                    } else {
                        " "
                    };
                    format!(
                        "{star} {:<24} {}{}  [{} folder(s)]",
                        text(row, "slug"),
                        text(row, "name"),
                        archived(row),
                        folders(row).len()
                    )
                })
                .collect::<Vec<_>>()
                .join("\n"));
        }
        "use" if p.first().is_none_or(|s| s.is_empty()) => {
            pdb::set_active(db, None).map_err(db_error)?;
            return Ok("Cleared active project".into());
        }
        _ => {}
    }
    let key = p[0];
    let project = pdb::lookup(db, key)
        .map_err(db_error)?
        .ok_or_else(|| error(format!("no such project: {key}")))?;
    let id = project["id"]
        .as_str()
        .ok_or_else(|| error("missing project id"))?;
    let slug = text(&project, "slug");
    let value = p.get(1).copied().unwrap_or_default();
    match action {
        "show" => Ok(print_project(&project)),
        "add-folder" => {
            let path = pdb::add_folder(
                db,
                id,
                value,
                options["label"].as_str(),
                options["primary"] == true,
            )
            .map_err(db_error)?;
            Ok(format!("Added {path} to {slug}"))
        }
        "remove-folder" => {
            if !pdb::remove_folder(db, id, value).map_err(db_error)? {
                return Err(error(format!("folder not in project: {value}")));
            }
            Ok(format!("Removed {value} from {slug}"))
        }
        "rename" => {
            pdb::update_project(db, id, &json!({"name":value})).map_err(db_error)?;
            Ok(format!("Renamed {slug} -> {value}"))
        }
        "set-primary" => {
            if !pdb::set_primary(db, id, value).map_err(db_error)? {
                return Err(error(format!("'{value}' is not a folder of {slug}; add it first with \x60amateras project add-folder\x60.")));
            }
            Ok(format!("Set primary of {slug} -> {value}"))
        }
        "use" => {
            pdb::set_active(db, Some(id)).map_err(db_error)?;
            Ok(format!("Active project: {slug}"))
        }
        "archive" => {
            pdb::archive_project(db, id).map_err(db_error)?;
            Ok(format!("Archived {slug}"))
        }
        "restore" => {
            pdb::restore_project(db, id).map_err(db_error)?;
            Ok(format!("Restored {slug}"))
        }
        "bind-board" => {
            pdb::update_project(db, id, &json!({"board_slug":value})).map_err(db_error)?;
            if value.trim().is_empty() {
                return Ok(format!("Unbound board from {slug}"));
            }
            board_workdir(board_home, value, text(&project, "primary_path"));
            Ok(format!("Bound {slug} -> board {value}"))
        }
        _ => Err(usage("unknown project action")),
    }
}
pub fn run(words: &[&str]) -> Result<String, (i32, String)> {
    let Some(cmd) = parse(words)? else {
        return Ok(USAGE.into());
    };
    if delegated_child() && !matches!(cmd.action, "list" | "ls" | "show") {
        return Err(error("delegated child cannot modify projects"));
    }
    let home = crate::amateras_constants::get_amateras_home().map_err(error)?;
    if !home.is_absolute() {
        return Err(error("expected absolute Amateras home"));
    }
    let board_home = std::env::var_os("AMATERAS_KANBAN_HOME")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.clone());
    let mut db = pdb::connect(&home).map_err(db_error)?;
    dispatch(&mut db, &board_home, cmd)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parse_before_opening_store() {
        assert!(run(&[]).unwrap().contains("bind-board"));
        assert_eq!(run(&["create", "one", "--primary"]).unwrap_err().0, 2);
        assert_eq!(run(&["show", "p", "unexpected"]).unwrap_err().0, 2);
        assert_eq!(
            run(&["add-folder", "p", "x", "--primary=foo"])
                .unwrap_err()
                .0,
            2
        );
        let c = parse(&[
            "create",
            "名前",
            "--slug=example",
            "--primary",
            "repo",
            "--use",
            "--",
            "-name",
        ])
        .unwrap()
        .unwrap();
        assert_eq!(c.options["primary_path"], "repo");
        assert_eq!(c.options["use"], true);
        assert_eq!(c.positional, ["名前", "-name"]);
        let add = parse(&[
            "add-folder",
            "work",
            "repo",
            "--primary",
            "--label",
            "source",
        ])
        .unwrap()
        .unwrap();
        assert_eq!(add.options["primary"], true);
        assert_eq!(add.options["label"], "source");
    }
    #[test]
    fn scoped_cli_lifecycle() {
        let mut db = Connection::open_in_memory().unwrap();
        pdb::init_db(&mut db).unwrap();
        let mut call =
            |words: &[&str]| dispatch(&mut db, Path::new("unused"), parse(words).unwrap().unwrap());
        assert_eq!(call(&["show", "absent"]).unwrap_err().0, 1);
        let created = call(&[
            "create",
            "Sample",
            "--slug",
            "sample",
            "--use",
            "--description",
            "About",
        ])
        .unwrap();
        assert!(created.contains("Created project sample ("));
        assert!(call(&["ls"]).unwrap().starts_with("* sample"));
        assert!(call(&["rename", "sample", "Renamed"])
            .unwrap()
            .contains("Renamed"));
        assert!(call(&["show", "sample"])
            .unwrap()
            .contains("name:    Renamed"));
        assert!(call(&["use"]).unwrap().starts_with("Cleared"));
        assert_eq!(call(&["archive", "sample"]).unwrap(), "Archived sample");
        assert!(call(&["list"]).unwrap().starts_with("No projects"));
        assert!(call(&["list", "--all"]).unwrap().contains("(archived)"));
        assert_eq!(call(&["restore", "sample"]).unwrap(), "Restored sample");
        assert_eq!(call(&["use", "sample"]).unwrap(), "Active project: sample");
    }
}
