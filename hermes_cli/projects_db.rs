//! Shared project database. Each connection retains its originating profile.
use rusqlite::{
    params, Connection, Error, OpenFlags, OptionalExtension, Result, Row, TransactionBehavior,
};
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    io,
    path::{Component, Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub const SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS projects (
    id            TEXT PRIMARY KEY,
    slug          TEXT NOT NULL UNIQUE,
    name          TEXT NOT NULL,
    description   TEXT,
    icon          TEXT,
    color         TEXT,
    board_slug    TEXT,
    primary_path  TEXT,
    created_at    INTEGER NOT NULL,
    archived      INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS project_folders (
    project_id  TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    path        TEXT NOT NULL,
    label       TEXT,
    is_primary  INTEGER NOT NULL DEFAULT 0,
    added_at    INTEGER NOT NULL,
    PRIMARY KEY (project_id, path)
);

CREATE INDEX IF NOT EXISTS idx_project_folders_path
    ON project_folders(path);

CREATE TABLE IF NOT EXISTS project_agents (
    project_id  TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    profile     TEXT NOT NULL,
    added_at    INTEGER NOT NULL,
    PRIMARY KEY (project_id, profile)
);

CREATE INDEX IF NOT EXISTS idx_project_agents_profile
    ON project_agents(profile, project_id);

CREATE TABLE IF NOT EXISTS project_active_by_profile (
    profile     TEXT PRIMARY KEY,
    project_id  TEXT REFERENCES projects(id) ON DELETE SET NULL
);

CREATE TABLE IF NOT EXISTS project_meta (
    key    TEXT PRIMARY KEY,
    value  TEXT
);

CREATE TABLE IF NOT EXISTS profile_repos (
    profile       TEXT NOT NULL,
    root          TEXT NOT NULL,
    label         TEXT,
    last_seen     INTEGER NOT NULL,
    PRIMARY KEY (profile, root)
);
"#;

fn invalid(msg: impl ToString) -> Error {
    Error::ToSqlConversionFailure(
        io::Error::new(io::ErrorKind::InvalidInput, msg.to_string()).into(),
    )
}
fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}
pub fn shared_projects_root(home: &Path) -> (PathBuf, String) {
    if let (Some(profiles), Some(name)) = (home.parent(), home.file_name()) {
        if profiles.ends_with("profiles") {
            if let Some(root) = profiles.parent() {
                return (root.to_owned(), name.to_string_lossy().to_lowercase());
            }
        }
    }
    (home.to_owned(), "default".into())
}
pub fn projects_db_path(home: &Path) -> PathBuf {
    shared_projects_root(home).0.join("projects.db")
}
pub fn normalize_slug(value: &str) -> Result<Option<String>> {
    let s = value.trim().to_ascii_lowercase();
    if s.is_empty() {
        return Ok(None);
    }
    if s.len() > 64
        || !s.as_bytes()[0].is_ascii_alphanumeric()
        || !s
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err(invalid(format!("invalid project slug {value:?}")));
    }
    Ok(Some(s))
}
pub fn canonical_agent(raw: &str) -> Result<String> {
    let name = normalize_slug(raw)?.ok_or_else(|| invalid("empty profile name"))?;
    if matches!(name.as_str(), "amateras" | "test" | "tmp" | "root" | "sudo") {
        return Err(invalid("reserved profile name"));
    }
    Ok(name)
}
fn safe_name(s: &str, branch: bool) -> String {
    let mut out = String::new();
    let mut separator = false;
    for c in s.trim().to_lowercase().chars() {
        if c.is_ascii_alphanumeric() || branch && matches!(c, '.' | '_' | '-') {
            if separator && !out.is_empty() {
                out.push('-');
            }
            separator = false;
            out.push(c);
        } else {
            separator = true;
        }
    }
    let mut name = out.trim_matches('-').to_owned();
    name.truncate(if branch { 40 } else { 64 });
    if name.is_empty() && !branch {
        return "project".into();
    }
    name.trim_end_matches('-').to_owned()
}
pub fn branch_name_for(project: &Value, task_id: &str, title: &str) -> String {
    let slug = project["slug"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| safe_name(project["name"].as_str().unwrap_or_default(), false));
    let suffix = safe_name(title, true);
    if suffix.is_empty() {
        format!("{slug}/{task_id}")
    } else {
        format!("{slug}/{task_id}-{suffix}")
    }
}
fn normalize_path(raw: &str) -> Result<String> {
    let raw = raw.trim();
    if raw.is_empty() || raw.contains('\0') {
        return Err(invalid("invalid project folder path"));
    }
    let path = if raw == "~" || raw.starts_with("~/") {
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .ok_or_else(|| invalid("missing home"))?;
        PathBuf::from(home).join(raw.trim_start_matches('~').trim_start_matches('/'))
    } else {
        PathBuf::from(raw)
    };
    let mut clean = PathBuf::new();
    for c in std::path::absolute(path).map_err(invalid)?.components() {
        match c {
            Component::ParentDir => {
                clean.pop();
            }
            Component::CurDir => {}
            _ => clean.push(c),
        }
    }
    clean
        .into_os_string()
        .into_string()
        .map_err(|_| invalid("non-UTF8 path"))
}
fn write<T>(db: &mut Connection, body: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let result = body(&tx)?;
    tx.commit()?;
    Ok(result)
}
fn has_table(db: &Connection, name: &str) -> Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?)",
        [name],
        |r| r.get(0),
    )
}
fn meta(db: &Connection, key: &str) -> Result<Option<String>> {
    db.query_row("SELECT value FROM project_meta WHERE key=?", [key], |r| {
        r.get(0)
    })
    .optional()
    .map(Option::flatten)
}
fn put(db: &Connection, key: &str, value: &str) -> Result<()> {
    db.execute(
        "INSERT OR REPLACE INTO project_meta(key,value) VALUES(?,?)",
        [key, value],
    )?;
    Ok(())
}
pub fn init_db(db: &mut Connection) -> Result<()> {
    db.busy_timeout(Duration::from_secs(5))?;
    db.execute_batch("PRAGMA foreign_keys=ON; PRAGMA trusted_schema=OFF;
        CREATE TEMP TABLE IF NOT EXISTS project_context(slot INTEGER PRIMARY KEY,profile TEXT NOT NULL);
        INSERT OR IGNORE INTO temp.project_context VALUES(1,'default');")?;
    write(db, |db| {
        db.execute_batch(SCHEMA_SQL)?;
        for col in [
            "description",
            "board_slug",
            "primary_path",
            "icon",
            "color",
            "archived",
        ] {
            if !db.query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info('projects') WHERE name=?)",
                [col],
                |r| r.get::<_, bool>(0),
            )? {
                let kind = if col == "archived" {
                    "INTEGER NOT NULL DEFAULT 0"
                } else {
                    "TEXT"
                };
                db.execute_batch(&format!("ALTER TABLE projects ADD COLUMN {col} {kind}"))?;
            }
        }
        if has_table(db, "discovered_repos")? && meta(db, "repos_imported")?.is_none() {
            db.execute_batch("INSERT OR IGNORE INTO profile_repos SELECT 'default',root,label,last_seen FROM discovered_repos")?;
            put(db, "repos_imported", "1")?;
        }
        db.execute_batch("INSERT OR IGNORE INTO project_agents SELECT p.id,'default',p.created_at FROM projects p
            WHERE NOT EXISTS(SELECT 1 FROM project_agents a WHERE a.project_id=p.id);
            INSERT OR IGNORE INTO project_active_by_profile SELECT 'default',p.id FROM projects p
            JOIN project_meta m ON m.key='active_id' AND m.value=p.id;")?;
        Ok(())
    })
}
pub(crate) fn profile(db: &Connection) -> Result<String> {
    db.query_row(
        "SELECT profile FROM temp.project_context WHERE slot=1",
        [],
        |r| r.get(0),
    )
}
pub fn connect(home: &Path) -> Result<Connection> {
    let (root, who) = shared_projects_root(home);
    let who = canonical_agent(&who)?;
    let file = root.join("projects.db");
    if file.is_symlink() {
        return Err(invalid("linked project database"));
    }
    std::fs::create_dir_all(&root).map_err(invalid)?;
    let mut db = Connection::open(&file)?;
    init_db(&mut db)?;
    db.execute(
        "UPDATE temp.project_context SET profile=? WHERE slot=1",
        [&who],
    )?;
    if who != "default" {
        migrate_profile(&mut db, &home.join("projects.db"), &who)?;
    }
    Ok(db)
}
fn unique_slug(db: &Connection, base: &str, legacy: Option<&str>) -> Result<String> {
    let used = |s: &str| {
        db.query_row(
            "SELECT EXISTS(SELECT 1 FROM projects WHERE slug=?)",
            [s],
            |r| r.get::<_, bool>(0),
        )
    };
    if !used(base)? {
        return Ok(base.into());
    }
    let suffix = |s: &str, t: &str| {
        let prefix = s
            .chars()
            .take(63usize.saturating_sub(t.len()))
            .collect::<String>();
        format!("{}-{t}", prefix.trim_end_matches(['-', '_']))
            .trim_start_matches(['-', '_'])
            .to_owned()
    };
    let candidate = legacy
        .map(|v| suffix(base, v))
        .unwrap_or_else(|| base.into());
    if !used(&candidate)? {
        return Ok(candidate);
    }
    for n in 2u64.. {
        let name = suffix(&candidate, &n.to_string());
        if !used(&name)? {
            return Ok(name);
        }
    }
    Err(invalid("no free slug"))
}
fn optional<T: rusqlite::types::FromSql>(r: &Row<'_>, name: &str) -> Result<Option<T>> {
    match r.get(name) {
        Err(Error::InvalidColumnName(_)) => Ok(None),
        other => other,
    }
}
fn migrate_profile(db: &mut Connection, path: &Path, who: &str) -> Result<()> {
    if path.is_symlink() {
        return Err(invalid("linked legacy project database"));
    }
    let stat = match path.metadata() {
        Ok(v) => v,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(invalid(e)),
    };
    let signature = format!(
        "{}:{}",
        stat.modified()
            .map_err(invalid)?
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos(),
        stat.len()
    );
    let key = format!("migrated_profile:{who}");
    if meta(db, &key)?.as_deref() == Some(&signature) {
        return Ok(());
    }
    let old = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    old.execute_batch("PRAGMA trusted_schema=OFF;BEGIN")?;
    if !has_table(&old, "projects")? {
        return Ok(());
    }
    write(db, |db| {
        if meta(db, &key)?.as_deref() == Some(&signature) {
            return Ok(());
        }
        let mut ids = BTreeSet::new();
        let mut stmt = old.prepare("SELECT * FROM projects")?;
        let mut projects = stmt.query([])?;
        while let Some(r) = projects.next()? {
            let id: String = r.get("id")?;
            let created = optional::<i64>(r, "created_at")?.unwrap_or_else(now);
            let old_slug = optional::<String>(r, "slug")?.unwrap_or_default();
            let base = normalize_slug(&old_slug)?.unwrap_or_else(|| "project".into());
            let slug = unique_slug(db, &base, Some(who))?;
            let name = optional::<String>(r, "name")?
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| id.clone());
            db.execute("INSERT INTO projects(id,slug,name,description,icon,color,board_slug,primary_path,created_at,archived)
                VALUES(?,?,?,?,?,?,?,?,?,?) ON CONFLICT(id) DO NOTHING",params![id,slug,name,optional::<String>(r,"description")?,
                optional::<String>(r,"icon")?,optional::<String>(r,"color")?,optional::<String>(r,"board_slug")?,
                optional::<String>(r,"primary_path")?,created,optional::<i64>(r,"archived")?.unwrap_or(0)])?;
            db.execute(
                "INSERT OR IGNORE INTO project_agents VALUES(?,?,?)",
                params![id, who, created],
            )?;
            ids.insert(id);
        }
        if has_table(&old, "project_folders")? {
            let mut stmt = old.prepare("SELECT * FROM project_folders")?;
            let mut folders = stmt.query([])?;
            while let Some(r) = folders.next()? {
                let id: String = r.get("project_id")?;
                if ids.contains(&id) {
                    db.execute(
                        "INSERT OR IGNORE INTO project_folders VALUES(?,?,?,?,?)",
                        params![
                            id,
                            r.get::<_, String>("path")?,
                            optional::<String>(r, "label")?,
                            optional::<i64>(r, "is_primary")?.unwrap_or(0),
                            optional::<i64>(r, "added_at")?.unwrap_or_else(now)
                        ],
                    )?;
                }
            }
        }
        if has_table(&old, "discovered_repos")? {
            let mut stmt = old.prepare("SELECT * FROM discovered_repos")?;
            let mut repos = stmt.query([])?;
            while let Some(r) = repos.next()? {
                if let Some(root) = optional::<String>(r, "root")?.filter(|s| !s.is_empty()) {
                    db.execute(
                        "INSERT OR REPLACE INTO profile_repos VALUES(?,?,?,?)",
                        params![
                            who,
                            root,
                            optional::<String>(r, "label")?,
                            optional::<i64>(r, "last_seen")?.unwrap_or_else(now)
                        ],
                    )?;
                }
            }
        }
        let mut active = if has_table(&old, "project_meta")? {
            meta(&old, "active_id")?
        } else {
            None
        };
        if active.is_none() && has_table(&old, "project_active_by_profile")? {
            active = old
                .query_row(
                    "SELECT project_id FROM project_active_by_profile WHERE profile=?",
                    [who],
                    |r| r.get(0),
                )
                .optional()?
                .flatten();
        }
        if let Some(id) = active.filter(|id| ids.contains(id)) {
            db.execute(
                "INSERT OR IGNORE INTO project_active_by_profile VALUES(?,?)",
                [who, &id],
            )?;
        }
        put(db, &key, &signature)
    })
}

fn visible(db: &Connection, who: &str, id: &str) -> Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM project_agents WHERE project_id=? AND profile=?)",
        [id, who],
        |r| r.get(0),
    )
}
fn agents(db: &Connection, id: &str) -> Result<Vec<String>> {
    let mut q =
        db.prepare("SELECT profile FROM project_agents WHERE project_id=? ORDER BY profile")?;
    let rows = q.query_map([id], |r| r.get(0))?;
    rows.collect()
}
fn load(db: &Connection, id: &str) -> Result<Value> {
    let mut project=db.query_row("SELECT * FROM projects WHERE id=?",[id],|r|{
        Ok(json!({"id":id,"slug":r.get::<_,String>("slug")?,"name":r.get::<_,String>("name")?,
            "description":optional::<String>(r,"description")?,"icon":optional::<String>(r,"icon")?,
            "color":optional::<String>(r,"color")?,"board_slug":optional::<String>(r,"board_slug")?,
            "primary_path":optional::<String>(r,"primary_path")?,"created_at":r.get::<_,i64>("created_at")?,
            "archived":optional::<bool>(r,"archived")?.unwrap_or(false)}))
    })?;
    let mut q=db.prepare("SELECT path,label,is_primary,added_at FROM project_folders WHERE project_id=? ORDER BY is_primary DESC,added_at,rowid")?;
    let folders = q
        .query_map([id], |r| {
            Ok(
                json!({"path":r.get::<_,String>(0)?,"label":r.get::<_,Option<String>>(1)?,
        "is_primary":r.get::<_,bool>(2)?,"added_at":r.get::<_,i64>(3)?}),
            )
        })?
        .collect::<Result<Vec<Value>>>()?;
    project["folders"] = Value::Array(folders);
    project["agents"] = json!(agents(db, id)?);
    Ok(project)
}
fn by_key(db: &Connection, who: &str, key: &str) -> Result<Option<Value>> {
    db.query_row(
        "SELECT p.id FROM projects p JOIN project_agents a ON p.id=a.project_id
        WHERE a.profile=?1 AND (p.id=?2 OR p.slug=lower(?2)) ORDER BY (p.id=?2) DESC LIMIT 1",
        [who, key],
        |r| load(db, &r.get::<_, String>(0)?),
    )
    .optional()
}
pub fn lookup(db: &Connection, key: &str) -> Result<Option<Value>> {
    by_key(db, &profile(db)?, key)
}
pub fn lookup_for(home: &Path, owner: Option<&str>, key: &str) -> Result<Option<Value>> {
    let (root, who) = shared_projects_root(home);
    let who = canonical_agent(owner.unwrap_or(&who))?;
    let path = root.join("projects.db");
    if path.is_symlink() {
        return Err(invalid("linked project database"));
    }
    if !path.try_exists().map_err(invalid)? {
        return Ok(None);
    }
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.execute_batch("PRAGMA trusted_schema=OFF;BEGIN")?;
    by_key(&db, &who, key)
}
pub(crate) fn list_for(db: &Connection, who: &str, archived: bool) -> Result<Vec<Value>> {
    let mut q = db.prepare(
        "SELECT p.id FROM projects p JOIN project_agents a ON p.id=a.project_id
        WHERE a.profile=? AND (? OR p.archived=0) ORDER BY p.created_at,p.rowid",
    )?;
    let rows = q.query_map(params![who, archived], |r| {
        load(db, &r.get::<_, String>(0)?)
    })?;
    rows.collect()
}
pub fn list_projects(db: &Connection, include_archived: bool) -> Result<Vec<Value>> {
    list_for(db, &profile(db)?, include_archived)
}
fn match_primary(db: &Connection, who: &str, path: &str, archived: bool) -> Result<Option<Value>> {
    for p in list_for(db, who, archived)? {
        if let Some(s) = p["primary_path"]
            .as_str()
            .or_else(|| p["folders"][0]["path"].as_str())
        {
            let other = normalize_path(s)?;
            if other == path || cfg!(windows) && other.eq_ignore_ascii_case(path) {
                return Ok(Some(p));
            }
        }
    }
    Ok(None)
}
pub fn find_by_primary_path(
    db: &Connection,
    path: &str,
    include_archived: bool,
) -> Result<Option<Value>> {
    match_primary(db, &profile(db)?, &normalize_path(path)?, include_archived)
}
pub fn project_for_path(
    db: &Connection,
    path: &str,
    include_archived: bool,
) -> Result<Option<Value>> {
    if path.trim().is_empty() {
        return Ok(None);
    }
    let target = PathBuf::from(normalize_path(path)?);
    let mut best = None;
    let mut depth = 0;
    for p in list_projects(db, include_archived)? {
        for v in p["folders"].as_array().into_iter().flatten() {
            if let Some(s) = v["path"].as_str() {
                if s.len() > depth && target.starts_with(s) {
                    best = Some(p.clone());
                    depth = s.len();
                }
            }
        }
    }
    Ok(best)
}
fn strings(v: &Value) -> Result<Vec<&str>> {
    if v.is_null() {
        return Ok(Vec::new());
    }
    v.as_array()
        .ok_or_else(|| invalid("expected array"))?
        .iter()
        .map(|x| x.as_str().ok_or_else(|| invalid("expected string")))
        .collect()
}
pub fn create_project(db: &mut Connection, input: &Value) -> Result<String> {
    let name = input["name"].as_str().unwrap_or_default().trim();
    if name.is_empty() {
        return Err(invalid("project name must not be empty"));
    }
    let who = profile(db)?;
    let attached = if input["agents"].is_null() {
        BTreeSet::from([who.clone()])
    } else {
        strings(&input["agents"])?
            .into_iter()
            .map(canonical_agent)
            .collect::<Result<BTreeSet<_>>>()?
    };
    if !attached.contains(&who) {
        return Err(invalid("creating agent must be attached"));
    }
    let base = normalize_slug(input["slug"].as_str().unwrap_or_default())?
        .unwrap_or_else(|| safe_name(name, false));
    let board = normalize_slug(input["board_slug"].as_str().unwrap_or_default())?;
    let mut folders = Vec::new();
    for path in strings(&input["folders"])? {
        let path = normalize_path(path)?;
        if !folders.contains(&path) {
            folders.push(path);
        }
    }
    let primary = input["primary_path"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(normalize_path)
        .transpose()?
        .or_else(|| folders.first().cloned());
    if let Some(s) = &primary {
        if !folders.contains(s) {
            folders.insert(0, s.clone())
        }
    }
    write(db, |db| {
        if let Some(s) = &primary {
            if input["allow_duplicate_path"] != true {
                for agent in &attached {
                    if let Some(existing) = match_primary(db, agent, s, false)? {
                        return Err(invalid(format!(
                            "folder already belongs to project {}",
                            existing["slug"]
                        )));
                    }
                }
            }
        }
        let id: String =
            db.query_row("SELECT 'p_'||lower(hex(randomblob(4)))", [], |r| r.get(0))?;
        let stamp = now();
        db.execute("INSERT INTO projects(id,slug,name,description,icon,color,board_slug,primary_path,created_at,archived)
            VALUES(?,?,?,?,?,?,?,?,?,0)",params![id,unique_slug(db,&base,None)?,name,input["description"].as_str(),
            input["icon"].as_str(),input["color"].as_str(),board,primary,stamp])?;
        for path in folders {
            db.execute(
                "INSERT INTO project_folders VALUES(?,?,NULL,?,?)",
                params![id, path, Some(&path) == primary.as_ref(), stamp],
            )?;
        }
        for agent in attached {
            db.execute(
                "INSERT INTO project_agents VALUES(?,?,?)",
                params![id, agent, stamp],
            )?;
        }
        Ok(id)
    })
}
fn modify(
    db: &mut Connection,
    id: &str,
    f: impl FnOnce(&Connection) -> Result<bool>,
) -> Result<bool> {
    write(db, |db| {
        if visible(db, &profile(db)?, id)? {
            f(db)
        } else {
            Ok(false)
        }
    })
}
pub fn update_project(db: &mut Connection, id: &str, patch: &Value) -> Result<bool> {
    modify(db, id, |db| {
        let mut changed = false;
        for field in ["name", "description", "icon", "color", "board_slug"] {
            if let Some(v) = patch[field].as_str() {
                let value = match field {
                    "name" if v.trim().is_empty() => {
                        return Err(invalid("project name must not be empty"))
                    }
                    "name" => Some(v.trim().to_owned()),
                    "board_slug" => normalize_slug(v)?,
                    "icon" | "color" if v.is_empty() => None,
                    _ => Some(v.to_owned()),
                };
                changed |= db.execute(
                    &format!("UPDATE projects SET {field}=? WHERE id=?"),
                    params![value, id],
                )? > 0;
            }
        }
        Ok(changed)
    })
}
pub fn archive_project(db: &mut Connection, id: &str) -> Result<bool> {
    modify(db, id, |db| {
        Ok(db.execute("UPDATE projects SET archived=1 WHERE id=?", [id])? > 0)
    })
}
pub fn restore_project(db: &mut Connection, id: &str) -> Result<bool> {
    modify(db, id, |db| {
        Ok(db.execute("UPDATE projects SET archived=0 WHERE id=?", [id])? > 0)
    })
}
pub fn delete_project(db: &mut Connection, id: &str) -> Result<bool> {
    modify(db, id, |db| {
        let deleted = db.execute("DELETE FROM projects WHERE id=?", [id])? > 0;
        if deleted {
            db.execute(
                "DELETE FROM project_meta WHERE key='active_id' AND value=?",
                [id],
            )?;
        }
        Ok(deleted)
    })
}
fn primary_locked(db: &Connection, id: &str, path: Option<&str>) -> Result<()> {
    db.execute(
        "UPDATE project_folders SET is_primary=(path IS ?) WHERE project_id=?",
        params![path, id],
    )?;
    db.execute(
        "UPDATE projects SET primary_path=? WHERE id=?",
        params![path, id],
    )?;
    Ok(())
}
pub fn add_folder(
    db: &mut Connection,
    id: &str,
    path: &str,
    label: Option<&str>,
    is_primary: bool,
) -> Result<String> {
    let path = normalize_path(path)?;
    write(db, |db| {
        if !visible(db, &profile(db)?, id)? {
            return Err(invalid("no such project"));
        }
        db.execute("INSERT INTO project_folders VALUES(?,?,?,0,?) ON CONFLICT(project_id,path) DO UPDATE SET label=coalesce(excluded.label,project_folders.label)",params![id,path,label,now()])?;
        if is_primary
            || !db.query_row(
                "SELECT EXISTS(SELECT 1 FROM project_folders WHERE project_id=? AND is_primary=1)",
                [id],
                |r| r.get::<_, bool>(0),
            )?
        {
            primary_locked(db, id, Some(&path))?;
        }
        Ok(path)
    })
}
pub fn remove_folder(db: &mut Connection, id: &str, path: &str) -> Result<bool> {
    modify(db, id, |db| {
        let path = normalize_path(path)?;
        let primary = db
            .query_row(
                "SELECT is_primary FROM project_folders WHERE project_id=? AND path=?",
                params![id, path],
                |r| r.get::<_, bool>(0),
            )
            .optional()?;
        if primary.is_none() {
            return Ok(false);
        }
        db.execute(
            "DELETE FROM project_folders WHERE project_id=? AND path=?",
            params![id, path],
        )?;
        if primary == Some(true) {
            let next=db.query_row("SELECT path FROM project_folders WHERE project_id=? ORDER BY added_at,rowid LIMIT 1",[id],|r|r.get::<_,String>(0)).optional()?;
            primary_locked(db, id, next.as_deref())?;
        }
        Ok(true)
    })
}
pub fn set_primary(db: &mut Connection, id: &str, path: &str) -> Result<bool> {
    modify(db, id, |db| {
        let path = normalize_path(path)?;
        if !db.query_row(
            "SELECT EXISTS(SELECT 1 FROM project_folders WHERE project_id=? AND path=?)",
            params![id, path],
            |r| r.get::<_, bool>(0),
        )? {
            return Ok(false);
        }
        primary_locked(db, id, Some(&path))?;
        Ok(true)
    })
}
pub fn set_project_agents(db: &mut Connection, id: &str, names: &[String]) -> Result<Value> {
    let names = names
        .iter()
        .map(|s| canonical_agent(s))
        .collect::<Result<BTreeSet<_>>>()?;
    if names.is_empty() {
        return Err(invalid("at least one agent required"));
    }
    write(db, |db| {
        if !visible(db, &profile(db)?, id)? {
            return Err(invalid("no such project"));
        }
        for old in agents(db, id)? {
            if !names.contains(&old) {
                db.execute(
                    "DELETE FROM project_agents WHERE project_id=? AND profile=?",
                    [id, &old],
                )?;
                db.execute("UPDATE project_active_by_profile SET project_id=NULL WHERE project_id=? AND profile=?",[id,&old])?;
                if old == "default" {
                    db.execute(
                        "DELETE FROM project_meta WHERE key='active_id' AND value=?",
                        [id],
                    )?;
                }
            }
        }
        for agent in names {
            db.execute(
                "INSERT OR IGNORE INTO project_agents VALUES(?,?,?)",
                params![id, agent, now()],
            )?;
        }
        load(db, id)
    })
}
pub fn set_active(db: &mut Connection, id: Option<&str>) -> Result<()> {
    write(db, |db| {
        let who = profile(db)?;
        if let Some(id) = id {
            if !visible(db, &who, id)? {
                return Err(invalid("no such project"));
            }
            db.execute(
                "INSERT OR REPLACE INTO project_active_by_profile VALUES(?,?)",
                [who.as_str(), id],
            )?;
            if who == "default" {
                put(db, "active_id", id)?;
            }
        } else {
            db.execute(
                "DELETE FROM project_active_by_profile WHERE profile=?",
                [&who],
            )?;
            if who == "default" {
                db.execute("DELETE FROM project_meta WHERE key='active_id'", [])?;
            }
        }
        Ok(())
    })
}
pub fn get_active_id(db: &Connection) -> Result<Option<String>> {
    let who = profile(db)?;
    match db
        .query_row(
            "SELECT project_id FROM project_active_by_profile WHERE profile=?",
            [&who],
            |r| r.get(0),
        )
        .optional()?
    {
        Some(v) => Ok(v),
        None if who == "default" => meta(db, "active_id"),
        None => Ok(None),
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct ProjectFolder {
        path: String,
        label: Option<String> => null,
        is_primary: bool => false,
        added_at: i64 => 0,
    }
}

crate::native::failure::named! {
    DiscoveryPolicyChanged: ["RuntimeError", "Exception"],
}

crate::native::patterns::compiled!(SLUG_PATTERN, r#"^[a-z0-9][a-z0-9\-_]{0,63}$"#);

crate::native::patterns::compiled!(BRANCH_SAFE_PATTERN, r#"[^a-z0-9._-]+"#);

crate::native::inputs::required! {
    Folder {
        path,
        project_id,
    }
    Nxt {
        path,
    }
    Row {
        archived,
        created_at,
        id,
        name,
        primary_path,
        profile,
        project_id,
        slug,
        value,
    }
    WasPrimary {
        is_primary,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Keys {
        archived ["archived"],
    }
    Removed {
        default_field ["default"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn folders_active_pointer_and_visibility() -> Result<()> {
        let mut db = Connection::open_in_memory()?;
        init_db(&mut db)?;
        let id = create_project(
            &mut db,
            &json!({"name":"My project","folders":["a","b","a"]}),
        )?;
        let p = lookup(&db, "MY-PROJECT")?.unwrap();
        assert_eq!(p["id"], id);
        assert_eq!(p["folders"].as_array().unwrap().len(), 2);
        assert!(create_project(&mut db, &json!({"name":"Other","primary_path":"a"})).is_err());
        assert!(set_primary(&mut db, &id, "b")?);
        assert!(remove_folder(&mut db, &id, "b")?);
        assert_eq!(find_by_primary_path(&db, "a", false)?.unwrap()["id"], id);
        assert!(archive_project(&mut db, &id)?);
        assert!(list_projects(&db, false)?.is_empty());
        assert!(restore_project(&mut db, &id)?);
        set_active(&mut db, Some(&id))?;
        set_project_agents(&mut db, &id, &["Other".into()])?;
        assert_eq!(get_active_id(&db)?, None);
        assert!(lookup(&db, &id)?.is_none());
        assert!(!delete_project(&mut db, &id)?);
        assert!(by_key(&db, "other", &id)?.is_some());
        Ok(())
    }
    #[test]
    fn legacy_default_backfill_is_idempotent() -> Result<()> {
        let mut db = Connection::open_in_memory()?;
        db.execute_batch("CREATE TABLE projects(id TEXT PRIMARY KEY,slug TEXT UNIQUE,name TEXT,created_at INTEGER);
            INSERT INTO projects VALUES('p_1','one','One',1);
            CREATE TABLE project_meta(key TEXT PRIMARY KEY,value TEXT);
            INSERT INTO project_meta VALUES('active_id','p_1')")?;
        init_db(&mut db)?;
        init_db(&mut db)?;
        assert_eq!(get_active_id(&db)?.as_deref(), Some("p_1"));
        assert_eq!(lookup(&db, "one")?.unwrap()["agents"], json!(["default"]));
        assert!(delete_project(&mut db, "p_1")?);
        assert_eq!(get_active_id(&db)?, None);
        Ok(())
    }
}

fn policy_slot(who: &str) -> String {
    if who == "default" {
        "repo_discovery_policy".into()
    } else {
        format!("repo_discovery_policy:{who}")
    }
}
pub fn get_discovery_policy_key(db: &Connection) -> Result<Option<String>> {
    meta(db, &policy_slot(&profile(db)?))
}
fn clear_repos(db: &Connection, who: &str, clear: bool, key: Option<&str>) -> Result<()> {
    if clear {
        db.execute("DELETE FROM profile_repos WHERE profile=?", [who])?;
    }
    if let Some(k) = key {
        put(db, &policy_slot(who), k)?;
    }
    Ok(())
}
pub fn clear_discovered_repos(db: &mut Connection, policy: Option<&str>) -> Result<()> {
    write(db, |db| clear_repos(db, &profile(db)?, true, policy))
}
pub fn reconcile_discovered_repos_policy(
    db: &mut Connection,
    key: &str,
    preserve_unversioned: bool,
) -> Result<bool> {
    write(db, |db| {
        let old = get_discovery_policy_key(db)?;
        if old.as_deref() == Some(key) {
            return Ok(false);
        }
        let clear = old.is_some() || !preserve_unversioned;
        clear_repos(db, &profile(db)?, clear, Some(key))?;
        Ok(clear)
    })
}
pub fn record_discovered_repos(
    db: &mut Connection,
    repos: &[(String, Option<String>)],
    replace: bool,
    key: Option<&str>,
    only_if_current: bool,
) -> Result<usize> {
    write(db, |db| {
        let who = profile(db)?;
        if only_if_current
            && get_discovery_policy_key(db)?
                .as_deref()
                .is_some_and(|old| Some(old) != key)
        {
            return Err(invalid("discovery policy changed"));
        }
        clear_repos(db, &who, replace, key)?;
        let stamp = now();
        for (path, label) in repos {
            let root = normalize_path(path)?;
            let label = label
                .as_deref()
                .filter(|s| !s.is_empty())
                .or_else(|| Path::new(&root).file_name()?.to_str())
                .unwrap_or(&root);
            db.execute("INSERT OR REPLACE INTO profile_repos(profile,root,label,last_seen) VALUES(?,?,?,?)",params![who,root,label,stamp])?;
        }
        Ok(repos.len())
    })
}
pub fn list_discovered_repos(db: &Connection) -> Result<Vec<Value>> {
    let mut q = db.prepare(
        "SELECT root,label,last_seen FROM profile_repos WHERE profile=? ORDER BY last_seen DESC",
    )?;
    let rows=q.query_map([profile(db)?],|r|Ok(json!({"root":r.get::<_,String>(0)?,"label":r.get::<_,Option<String>>(1)?,"last_seen":r.get::<_,i64>(2)?})))?;
    rows.collect()
}
/// Perform cleanup only for the profile explicitly selected at connection time.
pub fn detach_profile(db: &mut Connection) -> Result<usize> {
    let who = profile(db)?;
    if who == "default" {
        return Ok(0);
    }
    write(db, |db| {
        clear_repos(db, &who, true, None)?;
        db.execute(
            "DELETE FROM project_meta WHERE key IN (?,?)",
            [policy_slot(&who), format!("migrated_profile:{who}")],
        )?;
        db.execute(
            "DELETE FROM project_active_by_profile WHERE profile=?",
            [&who],
        )?;
        let orphaned=db.execute("DELETE FROM projects WHERE id IN(SELECT project_id FROM project_agents WHERE profile=?1)
            AND NOT EXISTS(SELECT 1 FROM project_agents WHERE project_id=projects.id AND profile<>?1)",[&who])?;
        db.execute("DELETE FROM project_agents WHERE profile=?", [&who])?;
        db.execute("DELETE FROM project_meta WHERE key='active_id' AND NOT EXISTS(SELECT 1 FROM projects WHERE id=project_meta.value)",[])?;
        Ok(orphaned)
    })
}
pub fn rename_profile_agents(db: &mut Connection, new_name: &str) -> Result<()> {
    let old = profile(db)?;
    let new = canonical_agent(new_name)?;
    if old == "default" || new == "default" || old == new {
        return Ok(());
    }
    write(db, |db| {
        db.execute(
            "INSERT OR IGNORE INTO project_agents(project_id,profile,added_at)
            SELECT project_id,?,added_at FROM project_agents WHERE profile=?",
            [&new, &old],
        )?;
        db.execute("DELETE FROM project_agents WHERE profile=?", [&old])?;
        db.execute(
            "INSERT OR IGNORE INTO project_active_by_profile(profile,project_id)
            SELECT ?,project_id FROM project_active_by_profile WHERE profile=?",
            [&new, &old],
        )?;
        db.execute(
            "DELETE FROM project_active_by_profile WHERE profile=?",
            [&old],
        )?;
        db.execute(
            "UPDATE OR REPLACE profile_repos SET profile=? WHERE profile=?",
            [&new, &old],
        )?;
        db.execute(
            "UPDATE OR REPLACE project_meta SET key=? WHERE key=?",
            [policy_slot(&new), policy_slot(&old)],
        )?;
        let marker = format!("migrated_profile:{old}");
        db.execute("INSERT OR IGNORE INTO project_meta(key,value) SELECT ?,value FROM project_meta WHERE key=?",
            params![format!("migrated_profile:{new}"),marker])?;
        db.execute("DELETE FROM project_meta WHERE key=?", [marker])?;
        db.execute(
            "UPDATE temp.project_context SET profile=? WHERE slot=1",
            [new],
        )?;
        Ok(())
    })
}
/// Clone a consistent read snapshot of the selected profile into a separate staging DB.
pub fn clone_profile_projects(source: &Connection, staging: &Path, keep_ids: bool) -> Result<()> {
    let (projects, active) = {
        let snapshot = source.unchecked_transaction()?;
        let projects = list_projects(&snapshot, true)?;
        let active = get_active_id(&snapshot)?;
        snapshot.commit()?;
        (projects, active)
    };
    if projects.is_empty() {
        return Ok(());
    }
    let file = staging.join("projects.db");
    if staging.is_symlink() || file.try_exists().map_err(invalid)? || file.is_symlink() {
        return Err(invalid("expected an unused staging database"));
    }
    std::fs::create_dir_all(staging).map_err(invalid)?;
    std::fs::File::create_new(&file).map_err(invalid)?;
    let mut db = Connection::open(&file)?;
    init_db(&mut db)?;
    write(&mut db, |db| {
        for p in projects {
            let old = p["id"].as_str().ok_or_else(|| invalid("missing id"))?;
            let id: String = if keep_ids {
                old.to_owned()
            } else {
                db.query_row("SELECT 'p_'||lower(hex(randomblob(4)))", [], |r| r.get(0))?
            };
            db.execute("INSERT INTO projects(id,slug,name,description,icon,color,board_slug,primary_path,created_at,archived)
                VALUES(?,?,?,?,?,?,?,?,?,?)",params![id,p["slug"].as_str(),p["name"].as_str(),p["description"].as_str(),
                p["icon"].as_str(),p["color"].as_str(),p["board_slug"].as_str(),p["primary_path"].as_str(),
                p["created_at"].as_i64(),p["archived"].as_bool()])?;
            for folder in p["folders"].as_array().into_iter().flatten() {
                db.execute(
                    "INSERT INTO project_folders VALUES(?,?,?,?,?)",
                    params![
                        id,
                        folder["path"].as_str(),
                        folder["label"].as_str(),
                        folder["is_primary"].as_bool(),
                        folder["added_at"].as_i64()
                    ],
                )?;
            }
            if active.as_deref() == Some(old) {
                put(db, "active_id", &id)?;
            }
        }
        Ok(())
    })
}

#[cfg(test)]
mod discovery_tests {
    use super::*;
    #[test]
    fn stale_scanner_cannot_replace_newer_results() -> Result<()> {
        let mut db = Connection::open_in_memory()?;
        init_db(&mut db)?;
        let repos = vec![("repo".to_string(), None)];
        record_discovered_repos(&mut db, &repos, true, Some("new"), true)?;
        assert!(record_discovered_repos(&mut db, &[], true, Some("old"), true).is_err());
        assert_eq!(list_discovered_repos(&db)?[0]["label"], "repo");
        assert!(reconcile_discovered_repos_policy(
            &mut db,
            "different",
            true
        )?);
        assert!(list_discovered_repos(&db)?.is_empty());
        Ok(())
    }
}
