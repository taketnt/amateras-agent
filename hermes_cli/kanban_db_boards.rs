//! Shared-root metadata. Database-only directories are never live boards.
use rusqlite::Connection;
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

pub const DEFAULT_BOARD: &str = "default";
pub fn normalize_board_slug(raw: &str) -> Result<String, String> {
    let slug = raw.trim().to_lowercase();
    if slug.is_empty() {
        return Err("board slug is required".into());
    }
    if slug.len() > 64
        || !slug.as_bytes()[0].is_ascii_alphanumeric()
        || !slug
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    {
        return Err(format!("invalid board slug '{raw}': must be 1-64 chars, lowercase alphanumerics / hyphens / underscores, not starting with '-' or '_'"));
    }
    Ok(slug)
}
fn slug_or_default(board: &str) -> Result<String, String> {
    if board.trim().is_empty() {
        Ok(DEFAULT_BOARD.into())
    } else {
        normalize_board_slug(board)
    }
}
pub fn default_board_display_name(slug: &str) -> String {
    let words = slug
        .split(['_', '-'])
        .filter(|p| !p.is_empty())
        .map(|p| {
            let mut c = p.chars();
            c.next().unwrap_or_default().to_uppercase().to_string() + &c.as_str().to_lowercase()
        })
        .collect::<Vec<_>>()
        .join(" ");
    if words.is_empty() {
        slug.to_owned()
    } else {
        words
    }
}
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn io(e: std::io::Error) -> String {
    e.to_string()
}
fn write(path: &Path, data: &str) -> Result<(), String> {
    let parent = path.parent().ok_or("invalid board path")?;
    fs::create_dir_all(parent).map_err(io)?;
    let tmp = parent.join(format!(
        ".board-{}-{}.tmp",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    use std::io::Write;
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&tmp)
        .map_err(io)?;
    let result = file
        .write_all(data.as_bytes())
        .and_then(|_| file.sync_all());
    drop(file);
    let result = result.and_then(|_| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result.map_err(io)
}
pub struct Boards<'a> {
    /// Trusted shared Amateras root, or the host's AMATERAS_KANBAN_HOME.
    pub home: &'a Path,
    pub delegated_child: bool,
    pub current_override: Option<&'a str>,
}
impl Boards<'_> {
    pub fn check_mutation(&self) -> Result<(), String> {
        if self.delegated_child || super::kanban_db_connect::delegated_child() {
            return Err("delegate_task child contexts cannot mutate Kanban tasks or boards".into());
        }
        let root = self.home.join("kanban");
        if root.is_symlink() || self.boards_root().is_symlink() {
            return Err("linked board root".into());
        }
        Ok(())
    }
    pub fn boards_root(&self) -> PathBuf {
        self.home.join("kanban/boards")
    }
    pub fn board_dir(&self, board: &str) -> Result<PathBuf, String> {
        let dir = self.boards_root().join(slug_or_default(board)?);
        if dir.is_symlink() {
            return Err("linked board directory".into());
        }
        Ok(dir)
    }
    pub fn board_metadata_path(&self, board: &str) -> Result<PathBuf, String> {
        Ok(self.board_dir(board)?.join("board.json"))
    }
    pub fn kanban_db_path(&self, board: &str) -> Result<PathBuf, String> {
        let slug = slug_or_default(board)?;
        Ok(if slug == DEFAULT_BOARD {
            self.home.join("kanban.db")
        } else {
            self.board_dir(&slug)?.join("kanban.db")
        })
    }
    pub fn board_exists(&self, board: &str) -> bool {
        slug_or_default(board).is_ok_and(|s| {
            s == DEFAULT_BOARD || self.board_metadata_path(&s).is_ok_and(|p| p.exists())
        })
    }
    pub fn get_current_board(&self) -> String {
        let file = fs::read_to_string(self.home.join("kanban/current")).unwrap_or_default();
        let env = std::env::var("AMATERAS_KANBAN_BOARD").unwrap_or_default();
        for candidate in [
            self.current_override.unwrap_or_default(),
            env.as_str(),
            file.trim_start_matches('\u{feff}'),
        ] {
            if let Ok(s) = normalize_board_slug(candidate) {
                if self.board_exists(&s)
                    && self
                        .read_board_metadata(&s)
                        .is_ok_and(|m| m["archived"] != true)
                {
                    return s;
                }
            }
        }
        DEFAULT_BOARD.into()
    }
    pub fn set_current_board(&self, slug: &str) -> Result<(), String> {
        self.check_mutation()?;
        let slug = normalize_board_slug(slug)?;
        if !self.board_exists(&slug) {
            return Err(format!("board '{slug}' does not exist"));
        }
        if self.read_board_metadata(&slug)?["archived"] == true {
            return Err(format!("board '{slug}' is archived."));
        }
        write(&self.home.join("kanban/current"), &format!("{slug}\n"))
    }
    pub fn read_board_metadata(&self, board: &str) -> Result<Value, String> {
        let slug = slug_or_default(board)?;
        let mut meta = json!({"name":default_board_display_name(&slug),"description":"","icon":"","color":"",
            "default_workdir":null,"project_id":null,"project_profile":null,"created_at":null,"archived":false});
        if let Ok(raw) = fs::read_to_string(self.board_metadata_path(&slug)?) {
            if let Ok(Value::Object(fields)) =
                serde_json::from_str(raw.trim_start_matches('\u{feff}'))
            {
                meta.as_object_mut().unwrap().extend(fields);
            }
        }
        meta["slug"] = json!(slug);
        meta["db_path"] = json!(self.kanban_db_path(&slug)?.to_string_lossy());
        Ok(meta)
    }
    pub fn write_board_metadata(&self, board: &str, changes: &Value) -> Result<Value, String> {
        self.check_mutation()?;
        let slug = slug_or_default(board)?;
        let mut meta = self.read_board_metadata(&slug)?;
        let db = meta
            .as_object_mut()
            .unwrap()
            .remove("db_path")
            .unwrap_or_default();
        if let Some(name) = changes["name"].as_str() {
            meta["name"] = if name.trim().is_empty() {
                json!(default_board_display_name(&slug))
            } else {
                json!(name.trim())
            };
        }
        for k in ["description", "icon", "color"] {
            if changes[k].is_string() {
                meta[k] = changes[k].clone();
            }
        }
        if changes["archived"].is_boolean() {
            meta["archived"] = changes["archived"].clone();
        }
        if changes["project_id"].is_string() && changes["project_profile"].is_null() {
            meta["project_profile"] = Value::Null;
        }
        for k in ["default_workdir", "project_id", "project_profile"] {
            if let Some(s) = changes[k].as_str() {
                meta[k] = if s.is_empty() { Value::Null } else { json!(s) };
            }
        }
        if meta["created_at"].as_i64().unwrap_or_default() == 0 {
            meta["created_at"] = json!(now());
        }
        write(
            &self.board_metadata_path(&slug)?,
            &(serde_json::to_string_pretty(&meta).map_err(|e| e.to_string())? + "\n"),
        )?;
        meta["db_path"] = db;
        Ok(meta)
    }
    pub fn create_board(&self, board: &str, changes: &Value) -> Result<Value, String> {
        self.check_mutation()?;
        let slug = normalize_board_slug(board)?;
        let path = self.kanban_db_path(&slug)?;
        if path.is_symlink() {
            return Err("linked board database".into());
        }
        let mut fields = changes
            .as_object()
            .cloned()
            .map(Value::Object)
            .unwrap_or_else(|| json!({}));
        fields["archived"] = json!(false);
        let meta = self.write_board_metadata(&slug, &fields)?;
        let mut db = Connection::open(path).map_err(|e| e.to_string())?;
        super::kanban_db_connect::init_db(&mut db).map_err(|e| e.to_string())?;
        Ok(meta)
    }
    pub fn list_boards(&self, include_archived: bool) -> Result<Vec<Value>, String> {
        let mut rows = vec![self.read_board_metadata(DEFAULT_BOARD)?];
        let root = self.boards_root();
        if root.is_dir() {
            let mut entries = fs::read_dir(root)
                .map_err(io)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(io)?;
            entries.sort_by_key(|d| d.file_name().to_string_lossy().to_lowercase());
            for d in entries {
                if !d.file_type().map_err(io)?.is_dir() || !d.path().join("board.json").exists() {
                    continue;
                }
                let Ok(s) = normalize_board_slug(&d.file_name().to_string_lossy()) else {
                    continue;
                };
                if rows.iter().any(|m| m["slug"].as_str() == Some(&s)) {
                    continue;
                }
                let meta = self.read_board_metadata(&s)?;
                if include_archived || meta["archived"] != true {
                    rows.push(meta);
                }
            }
        }
        Ok(rows)
    }
    pub fn retarget_project_owner(&self, old: &str, new: &str) -> Result<Vec<String>, String> {
        let mut changed = vec![];
        for m in self.list_boards(true)? {
            if m["project_profile"] == old {
                let slug = m["slug"].as_str().ok_or("missing slug")?;
                self.write_board_metadata(slug, &json!({"project_profile":new}))?;
                changed.push(slug.to_owned());
            }
        }
        Ok(changed)
    }
    pub fn remove_board(&self, board: &str, archive: bool) -> Result<Value, String> {
        self.check_mutation()?;
        let slug = normalize_board_slug(board)?;
        if slug == DEFAULT_BOARD {
            return Err("the 'default' board cannot be removed".into());
        }
        let dir = self.board_dir(&slug)?;
        if !dir.join("board.json").is_file() {
            return Err(format!("board '{slug}' does not exist"));
        }
        if self.get_current_board() == slug {
            match fs::remove_file(self.home.join("kanban/current")) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(io(e)),
                _ => {}
            }
        }
        if !archive {
            fs::remove_dir_all(dir).map_err(io)?;
            return Ok(json!({"slug":slug,"action":"deleted","new_path":""}));
        }
        let mut prior = self.read_board_metadata(&slug)?;
        let root = self.boards_root().join("_archived");
        if root.is_symlink() {
            return Err("linked archive directory".into());
        }
        fs::create_dir_all(&root).map_err(io)?;
        let base = format!("{slug}-{}", now());
        let mut target = root.join(&base);
        let mut n = 0;
        while target.exists() || target.is_symlink() {
            n += 1;
            target = root.join(format!("{base}-{n}"));
        }
        fs::rename(dir, &target).map_err(io)?;
        prior["archived"] = json!(true);
        self.write_board_metadata(&slug, &prior)?;
        Ok(json!({"slug":slug,"action":"archived","new_path":target.to_string_lossy()}))
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Meta {
        archived,
        created_at,
        project_profile,
    }
    PriorMeta {
        color,
        default_workdir,
        description,
        icon,
        name,
        project_id,
        project_profile,
    }
}

crate::native::inputs::required! {
    Meta {
        slug,
    }
}

crate::native::inputs::edits! {
    Meta {
        pop_db_path remove ["db_path"] => null,
    }
}

crate::native::inputs::assign! {
    Meta {
        set_archived ["archived"],
        set_created_at ["created_at"],
        set_db_path ["db_path"],
        set_name ["name"],
    }
    Raw {
        set_slug ["slug"],
    }
}

crate::native::inputs::checks! {
    Meta {
        has_archived ["archived"] truthy,
        has_created_at ["created_at"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn slug_rules() {
        assert_eq!(normalize_board_slug("  Lab_2-X ").unwrap(), "lab_2-x");
        assert_eq!(default_board_display_name("lab_2-x"), "Lab 2 X");
        for invalid in ["_archived", "../a", "x/a", "", "-a"] {
            assert!(normalize_board_slug(invalid).is_err());
        }
    }
}
