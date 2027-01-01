//! Workspace selection and conservative cleanup across local boards.
use super::{
    kanban_db_boards::{normalize_board_slug, Boards},
    kanban_db_connect::{check_write, write_txn},
};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    fs,
    path::{Component, Path, PathBuf},
    time::Duration,
};
pub type WorkspaceResult<T> = Result<T, String>;
fn error(e: impl ToString) -> String {
    e.to_string()
}
fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or_default().trim()
}
fn valid_component(s: &str) -> bool {
    !s.is_empty()
        && !matches!(s, "." | "..")
        && !s.contains(['/', '\\', ':'])
        && !s.chars().any(char::is_control)
}
fn checked_path(p: &Path) -> WorkspaceResult<()> {
    if !p.is_absolute() || p.components().any(|x| x == Component::ParentDir) {
        return Err("Expected an absolute workspace path without traversal".into());
    }
    Ok(())
}
fn expand(path: &Path, user_home: &Path) -> PathBuf {
    path.strip_prefix("~")
        .map_or_else(|_| path.to_owned(), |suffix| user_home.join(suffix))
}
/// Resolve even a missing leaf. A dangling symlink is never treated as a missing directory.
fn resolve(path: &Path) -> WorkspaceResult<PathBuf> {
    checked_path(path)?;
    for parent in path.ancestors() {
        match parent.symlink_metadata() {
            Ok(_) => {
                return Ok(parent
                    .canonicalize()
                    .map_err(error)?
                    .join(path.strip_prefix(parent).map_err(error)?))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(error(e)),
        }
    }
    Err("Cannot resolve workspace".into())
}
pub struct Layout<'a> {
    pub boards: Boards<'a>,
    pub user_home: &'a Path,
    /// Effective AMATERAS_KANBAN_WORKSPACES_ROOT after applying the caller's board fence.
    pub override_root: Option<&'a Path>,
}
impl Layout<'_> {
    fn board(&self, slug: Option<&str>) -> WorkspaceResult<String> {
        normalize_board_slug(
            slug.filter(|s| !s.is_empty())
                .unwrap_or(&self.boards.get_current_board()),
        )
    }
    pub fn workspaces_root(&self, board: &str) -> WorkspaceResult<PathBuf> {
        if let Some(root) = self.override_root {
            return Ok(expand(root, self.user_home));
        }
        if board == "default" {
            Ok(self.boards.home.join("kanban/workspaces"))
        } else {
            Ok(self.boards.board_dir(board)?.join("workspaces"))
        }
    }
    fn sibling_dirs(&self) -> WorkspaceResult<Vec<PathBuf>> {
        let root = self.boards.boards_root();
        if !root.try_exists().map_err(error)? {
            return Ok(vec![]);
        }
        let mut paths = vec![];
        for entry in fs::read_dir(root).map_err(error)? {
            let e = entry.map_err(error)?;
            let kind = e.file_type().map_err(error)?;
            if kind.is_symlink() {
                return Err("Linked board directory".into());
            }
            if kind.is_dir() {
                paths.push(e.path());
            }
        }
        Ok(paths)
    }
    pub fn managed_scratch_path_info(
        &self,
        path: &Path,
    ) -> WorkspaceResult<(bool, Option<String>)> {
        let real = resolve(path)?;
        let mut roots = vec![];
        if let Some(root) = self.override_root {
            roots.push((expand(root, self.user_home), None));
        }
        roots.push((
            self.boards.home.join("kanban/workspaces"),
            Some("default".into()),
        ));
        for dir in self.sibling_dirs()? {
            roots.push((
                dir.join("workspaces"),
                dir.file_name().and_then(|s| s.to_str()).map(str::to_owned),
            ));
        }
        for (root, board) in roots {
            if root.is_symlink() || root.parent().is_none() {
                continue;
            }
            let base = resolve(&root)?;
            if board.is_some() {
                let suffix = root.strip_prefix(self.boards.home).map_err(error)?;
                if base != resolve(self.boards.home)?.join(suffix) {
                    continue;
                }
            }
            if real != base
                && real.starts_with(&base)
                && ((path != root && path.starts_with(&root))
                    || (path != base && path.starts_with(&base)))
                && !path.is_symlink()
            {
                return Ok((true, board));
            }
        }
        Ok((false, None))
    }
}
#[derive(Clone, Debug)]
pub struct Checkout {
    pub top: PathBuf,
    pub common_dir: PathBuf,
    pub linked: bool,
    pub branch: Option<String>,
}
pub enum Action<'a> {
    Directory(&'a Path),
    AddTree(&'a Path, &'a Path, &'a str, bool),
    RemoveTree(&'a Path, &'a Path),
    RemoveScratch(&'a Path),
    RemoveBranch(&'a Path, &'a str),
    RemoveDeadSession(&'a str),
    SetColumn(&'a str, &'a str),
    RecordEvent(&'a str, &'a Value),
    MarkTip(&'a Path),
}
pub trait WorkspaceHost {
    /// Authorize the exact board, task and operation. Recheck identity and path at execution.
    fn authorize(&mut self, db: &Connection, task: &str, action: &Action<'_>) -> bool;
    /// NFC normalization for cross-board comparisons. Return None when unavailable.
    fn path_key(&self, path: &Path) -> Option<PathBuf> {
        path.to_str().filter(|s| s.is_ascii()).map(PathBuf::from)
    }
    fn checkout(&self, path: &Path) -> WorkspaceResult<Option<Checkout>>;
    fn branch_exists(&self, repo: &Path, branch: &str) -> WorkspaceResult<bool>;
    /// Guarded git worktree add. Use HEAD only for a new branch, with a 60s timeout.
    fn add_tree(
        &mut self,
        repo: &Path,
        target: &Path,
        branch: &str,
        existing: bool,
    ) -> WorkspaceResult<()>;
    fn dirty_or_unpushed_or_blocked(&self, path: &Path) -> WorkspaceResult<bool>;
    fn leave_tree_if_needed(&mut self, path: &Path, repo: &Path) -> WorkspaceResult<()>;
    fn release_lsp(&mut self, path: &Path) -> WorkspaceResult<()>;
    /// Remove only a revalidated linked, clean, unshared checkout. Never force.
    fn remove_tree(&mut self, repo: &Path, target: &Path) -> WorkspaceResult<()>;
    fn remove_branch(&mut self, repo: &Path, branch: &str) -> WorkspaceResult<()>;
    fn remove_scratch(&mut self, path: &Path) -> WorkspaceResult<()>;
    fn only_dead_pane(&self, session: &str) -> bool;
    fn remove_dead_session(&mut self, session: &str);
    fn notice(&mut self, message: &str);
}
fn permit(
    db: &Connection,
    h: &mut impl WorkspaceHost,
    id: &str,
    action: Action<'_>,
) -> WorkspaceResult<()> {
    check_write(db).map_err(error)?;
    if !valid_component(id) || !h.authorize(db, id, &action) {
        return Err("Workspace operation refused".into());
    }
    Ok(())
}
fn usable_key(h: &impl WorkspaceHost, p: &Path) -> WorkspaceResult<PathBuf> {
    h.path_key(&resolve(p)?)
        .ok_or_else(|| "Path normalization unavailable".into())
}
fn uses_path(
    db: &Connection,
    skip: Option<&str>,
    key: &Path,
    layout: &Layout<'_>,
    host: &impl WorkspaceHost,
) -> WorkspaceResult<bool> {
    let mut q=db.prepare("SELECT DISTINCT workspace_path FROM tasks WHERE (?1 IS NULL OR id<>?1)
        AND workspace_path IS NOT NULL AND workspace_path<>'' AND status NOT IN ('done','archived','failed','cancelled')").map_err(error)?;
    let rows = q
        .query_map([skip], |r| r.get::<_, String>(0))
        .map_err(error)?;
    for row in rows {
        let p = expand(Path::new(&row.map_err(error)?), layout.user_home);
        if usable_key(host, &p)?.starts_with(key) {
            return Ok(true);
        }
    }
    Ok(false)
}
pub fn workspace_in_use_by_other(
    db: &Connection,
    id: &str,
    path: &Path,
    layout: &Layout<'_>,
    host: &impl WorkspaceHost,
) -> Option<&'static str> {
    let check = || -> WorkspaceResult<bool> {
        let key = usable_key(host, path)?;
        if uses_path(db, Some(id), &key, layout, host)? {
            return Ok(true);
        }
        let mut seen = BTreeSet::new();
        if let Some(s) = db.path().filter(|v| !v.is_empty()) {
            seen.insert(Path::new(s).canonicalize().map_err(error)?);
        }
        let mut dirs = layout.sibling_dirs()?;
        dirs.push(layout.boards.home.to_owned());
        for dir in dirs {
            let file = dir.join("kanban.db");
            if file.is_symlink() {
                return Err("Linked board database".into());
            }
            if !file.try_exists().map_err(error)? {
                continue;
            }
            let path = file.canonicalize().map_err(error)?;
            if !seen.insert(path.clone()) {
                continue;
            }
            let other = Connection::open_with_flags(
                path,
                OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
            )
            .map_err(error)?;
            other.busy_timeout(Duration::from_secs(1)).map_err(error)?;
            if uses_path(&other, None, &key, layout, host)? {
                return Ok(true);
            }
        }
        Ok(false)
    };
    match check() {
        Ok(true) => Some("shared"),
        Err(_) => Some("unknown"),
        Ok(false) => None,
    }
}
pub fn scratch_workspace(
    db: &Connection,
    id: &str,
    user_home: &Path,
) -> WorkspaceResult<Option<PathBuf>> {
    db.query_row("SELECT workspace_path FROM tasks WHERE id=? AND workspace_kind='scratch' AND workspace_path<>''",
        [id],|r|r.get::<_,String>(0)).optional().map(|p|p.map(|s|expand(Path::new(&s),user_home))).map_err(error)
}
pub fn anchor_relative_artifacts(
    db: &Connection,
    id: &str,
    metadata: &Value,
    caller: Option<&Path>,
    user_home: &Path,
) -> WorkspaceResult<Value> {
    let Some(items) = metadata["artifacts"].as_array() else {
        return Ok(metadata.clone());
    };
    let Some(raw) = db
        .query_row(
            "SELECT workspace_path FROM tasks WHERE id=? AND workspace_path<>''",
            [id],
            |r| r.get::<_, String>(0),
        )
        .optional()
        .map_err(error)?
    else {
        return Ok(metadata.clone());
    };
    let workspace = expand(Path::new(&raw), user_home);
    let root = resolve(&workspace)?;
    let mut bases = vec![workspace.clone()];
    if let Some(p) = caller {
        let cwd = resolve(&expand(p, user_home))?;
        if let Ok(suffix) = cwd.strip_prefix(&root) {
            if cwd != root {
                bases.push(workspace.join(suffix));
            }
        }
    }
    let mut seen = BTreeSet::new();
    let mut anchored = vec![];
    for item in items {
        let mut chosen = item.clone();
        let mut key = item.to_string();
        if let Some(s) = item
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.contains("://"))
        {
            let p = expand(Path::new(s), user_home);
            let mut first = None;
            let mut found: Option<(PathBuf, PathBuf)> = None;
            for base in &bases {
                let path = base.join(&p);
                let Ok(canonical) = resolve(&path) else {
                    continue;
                };
                if !canonical.starts_with(&root) {
                    continue;
                }
                first.get_or_insert((canonical.clone(), path.clone()));
                if path.is_file() {
                    if found.as_ref().is_some_and(|(prior, _)| prior != &canonical) {
                        return Err(format!("Ambiguous artifact {s}. List the full path."));
                    }
                    found = Some((canonical, path));
                }
            }
            if let Some((canonical, p)) = found.or(first) {
                key = format!("path:{}", canonical.display());
                chosen = json!(p);
            }
        }
        if seen.insert(key) {
            anchored.push(chosen);
        }
    }
    let mut out = metadata.clone();
    out["artifacts"] = Value::Array(anchored);
    Ok(out)
}
pub fn artifact_event_fields(metadata: &Value, user_home: &Path) -> Value {
    let paths: Vec<_> = metadata["artifacts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    let missing: Vec<_> = paths
        .iter()
        .copied()
        .filter(|s| {
            let path = expand(Path::new(s), user_home);
            !s.contains("://") && (!path.is_absolute() || !path.is_file())
        })
        .collect();
    let mut out = json!({});
    if !paths.is_empty() {
        out["artifacts"] = json!(paths);
    }
    if !missing.is_empty() {
        out["missing_artifacts"] = json!(missing);
    }
    out
}

fn ensure_tree(
    db: &Connection,
    h: &mut impl WorkspaceHost,
    id: &str,
    repo: &Path,
    target: &Path,
    branch: &str,
) -> WorkspaceResult<PathBuf> {
    checked_path(repo)?;
    checked_path(target)?;
    if branch.is_empty()
        || branch.starts_with('-')
        || branch.contains("..")
        || branch.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err("Invalid worktree branch".into());
    }
    let top = h.checkout(repo)?.ok_or("Missing git repository")?;
    if target.try_exists().map_err(error)? {
        if let Some(existing) = h.checkout(target)? {
            if existing.linked
                && existing.common_dir == top.common_dir
                && resolve(&existing.top)? == resolve(target)?
            {
                return resolve(target);
            }
        }
    }
    let exists = h.branch_exists(repo, branch)?;
    permit(db, h, id, Action::AddTree(repo, target, branch, exists))?;
    h.add_tree(repo, target, branch, exists)?;
    resolve(target)
}
fn repo_for_target(host: &impl WorkspaceHost, path: &Path) -> WorkspaceResult<Option<PathBuf>> {
    for p in path.ancestors() {
        if p.try_exists().map_err(error)? {
            if let Some(tree) = host.checkout(p)? {
                return Ok(Some(tree.top));
            }
        }
    }
    Ok(None)
}
pub fn resolve_workspace(
    db: &Connection,
    host: &mut impl WorkspaceHost,
    layout: &Layout<'_>,
    task: &Value,
    slug: Option<&str>,
) -> WorkspaceResult<PathBuf> {
    layout.boards.check_mutation()?;
    check_write(db).map_err(error)?;
    let id = text(task, "id");
    if !valid_component(id) {
        return Err("Invalid task ID".into());
    }
    let board = layout.board(slug)?;
    let raw = text(task, "workspace_path");
    let requested = expand(Path::new(raw), layout.user_home);
    if !raw.is_empty() {
        checked_path(&requested)?;
    }
    let path = match text(task, "workspace_kind") {
        "" | "scratch" if raw.is_empty() => layout.workspaces_root(&board)?.join(id),
        "" | "scratch" | "dir" if !raw.is_empty() => requested,
        "dir" => return Err("Directory workspace requires a path".into()),
        "worktree" => {
            let mut branch = text(task, "branch_name").to_owned();
            if branch.is_empty() {
                branch = format!("wt/{id}");
            }
            let anchored = |h: &mut _, repo: &Path| {
                ensure_tree(db, h, id, repo, &repo.join(".worktrees").join(id), &branch)
            };
            if raw.is_empty() {
                let meta = layout.boards.read_board_metadata(&board)?;
                let root = expand(Path::new(text(&meta, "default_workdir")), layout.user_home);
                checked_path(&root)?;
                let tree = host
                    .checkout(&root)?
                    .ok_or("Board default_workdir must be inside a git repo")?;
                return anchored(host, &tree.top);
            }
            let real = resolve(&requested)?;
            if requested.exists() {
                if let Some(tree) = host.checkout(&requested)? {
                    if tree.linked {
                        if tree.branch.as_deref() == Some(branch.as_str()) {
                            return Ok(real);
                        }
                        if let Some(repo) =
                            repo_for_target(host, requested.parent().ok_or("Missing parent")?)?
                        {
                            if resolve(&repo.join(".worktrees").join(id))? != real {
                                return anchored(host, &repo);
                            }
                        }
                        return Ok(real);
                    }
                    if resolve(&tree.top)? == real {
                        return anchored(host, &tree.top);
                    }
                }
            }
            let repo = repo_for_target(host, requested.parent().ok_or("Missing parent")?)?
                .ok_or("Worktree must be inside a git repo")?;
            return ensure_tree(db, host, id, &repo, &requested, &branch);
        }
        _ => return Err("Unknown workspace kind".into()),
    };
    checked_path(&path)?;
    permit(db, host, id, Action::Directory(&path))?;
    fs::create_dir_all(&path).map_err(error)?;
    Ok(path)
}
fn set_column(
    db: &mut Connection,
    h: &mut impl WorkspaceHost,
    id: &str,
    column: &str,
    value: &str,
) -> WorkspaceResult<()> {
    permit(db, h, id, Action::SetColumn(column, value))?;
    let sql = match column {
        "workspace_path" => "UPDATE tasks SET workspace_path=? WHERE id=?",
        "branch_name" => "UPDATE tasks SET branch_name=? WHERE id=?",
        _ => return Err("Unknown workspace column".into()),
    };
    write_txn(db, false, |tx| {
        tx.execute(sql, params![value, id]).map(|_| ())
    })
    .map_err(error)
}
pub fn set_workspace_path(
    db: &mut Connection,
    h: &mut impl WorkspaceHost,
    id: &str,
    path: &Path,
) -> WorkspaceResult<()> {
    checked_path(path)?;
    set_column(
        db,
        h,
        id,
        "workspace_path",
        path.to_str().ok_or("Invalid workspace path")?,
    )
}
pub fn set_branch_name(
    db: &mut Connection,
    h: &mut impl WorkspaceHost,
    id: &str,
    branch: &str,
) -> WorkspaceResult<()> {
    set_column(db, h, id, "branch_name", branch)
}
fn event(
    db: &mut Connection,
    h: &mut impl WorkspaceHost,
    id: &str,
    kind: &str,
    payload: Value,
) -> WorkspaceResult<()> {
    permit(db, h, id, Action::RecordEvent(kind, &payload))?;
    write_txn(db, false, |tx| {
        super::kanban_db::append_event(
            tx,
            id,
            kind,
            Some(payload),
            None,
            crate::cron::jobs_time::now_epoch() as i64,
        )
    })
    .map_err(error)
}
pub fn maybe_emit_scratch_tip(
    db: &mut Connection,
    h: &mut impl WorkspaceHost,
    layout: &Layout<'_>,
    id: &str,
    kind: &str,
) -> WorkspaceResult<()> {
    layout.boards.check_mutation()?;
    let sentinel = layout.boards.home.join(".scratch_tip_shown");
    if !matches!(kind, "" | "scratch") || sentinel.try_exists().map_err(error)? {
        return Ok(());
    }
    permit(db, h, id, Action::MarkTip(&sentinel))?;
    let msg="Scratch workspaces are deleted on completion. Use --workspace worktree: or --workspace dir:/abs/path to preserve output.";
    event(db, h, id, "tip_scratch_workspace", json!({"message":msg}))?;
    h.notice(msg);
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(sentinel)
        .map_err(error)?;
    Ok(())
}
fn active_children(db: &Connection, id: &str) -> WorkspaceResult<bool> {
    db.query_row("SELECT EXISTS(SELECT 1 FROM task_links l JOIN tasks t ON t.id=l.child_id WHERE l.parent_id=? AND t.status NOT IN ('done','archived','failed','cancelled'))",[id],|r|r.get(0)).map_err(error)
}
fn clean_tree(
    db: &Connection,
    h: &mut impl WorkspaceHost,
    id: &str,
    path: &Path,
    branch: &str,
) -> WorkspaceResult<()> {
    let Some(tree) = h.checkout(path)? else {
        return Ok(());
    };
    if !tree.linked || !tree.common_dir.ends_with(".git") || resolve(&tree.top)? != resolve(path)? {
        return Ok(());
    }
    let repo = tree.common_dir.parent().ok_or("Missing repository")?;
    if usable_key(h, path)? == usable_key(h, repo)? || h.dirty_or_unpushed_or_blocked(path)? {
        return Ok(());
    }
    permit(db, h, id, Action::RemoveTree(repo, path))?;
    h.leave_tree_if_needed(path, repo)?;
    h.release_lsp(path)?;
    if h.remove_tree(repo, path).is_err() {
        std::thread::sleep(Duration::from_millis(100));
        if !path.is_dir() || h.dirty_or_unpushed_or_blocked(path)? {
            return Ok(());
        }
        permit(db, h, id, Action::RemoveTree(repo, path))?;
        h.remove_tree(repo, path)?;
    }
    let branch = if branch.trim().is_empty() {
        format!("wt/{id}")
    } else {
        branch.trim().to_owned()
    };
    if branch.starts_with("wt/")
        && tree.branch.as_deref() == Some(branch.as_str())
        && !path.try_exists().map_err(error)?
    {
        permit(db, h, id, Action::RemoveBranch(repo, &branch))?;
        h.remove_branch(repo, &branch)?;
    }
    Ok(())
}
fn cleanup_one(
    db: &mut Connection,
    h: &mut impl WorkspaceHost,
    layout: &Layout<'_>,
    id: &str,
    parent: bool,
) -> WorkspaceResult<bool> {
    let row=db.query_row("SELECT workspace_kind,workspace_path,branch_name,assignee FROM tasks WHERE id=? AND status IN ('done','archived','failed','cancelled')",
        [id],|r|Ok((r.get::<_,String>(0)?,r.get::<_,Option<String>>(1)?,r.get::<_,Option<String>>(2)?,r.get::<_,Option<String>>(3)?))).optional().map_err(error)?;
    let Some((kind, raw, branch, who)) = row else {
        return Ok(false);
    };
    if !matches!(kind.as_str(), "scratch" | "worktree") {
        return Ok(true);
    }
    let Some(raw) = raw.filter(|s| !s.is_empty()) else {
        return Ok(true);
    };
    if active_children(db, id)? {
        return Ok(false);
    }
    let path = expand(Path::new(&raw), layout.user_home);
    checked_path(&path)?;
    if path.is_dir() && !path.is_symlink() {
        if let Some(reason) = workspace_in_use_by_other(db, id, &path, layout, h) {
            event(
                db,
                h,
                id,
                "workspace_cleanup_deferred_shared",
                json!({"path":path,"reason":reason}),
            )?;
        } else if kind == "worktree" {
            clean_tree(db, h, id, &path, branch.as_deref().unwrap_or(""))?;
        } else if layout.managed_scratch_path_info(&path)?.0 {
            permit(db, h, id, Action::RemoveScratch(&path))?;
            h.release_lsp(&path)?;
            h.remove_scratch(&path)?;
        }
    }
    if !parent {
        if let Some(agent) = who.filter(|s| valid_component(s)) {
            let name = format!("swarm-{agent}");
            if h.only_dead_pane(&name)
                && permit(db, h, id, Action::RemoveDeadSession(&name)).is_ok()
            {
                h.remove_dead_session(&name);
            }
        }
    }
    Ok(true)
}
/// Cleanup is best effort. A failed safety check keeps the checkout.
pub fn cleanup_workspace(
    db: &mut Connection,
    h: &mut impl WorkspaceHost,
    layout: &Layout<'_>,
    id: &str,
) {
    if layout.boards.check_mutation().is_err()
        || check_write(db).is_err()
        || cleanup_one(db, h, layout, id, false) != Ok(true)
    {
        return;
    }
    let parents: rusqlite::Result<Vec<String>> = (|| {
        let mut q = db.prepare("SELECT parent_id FROM task_links WHERE child_id=?")?;
        let rows = q.query_map([id], |r| r.get(0))?;
        rows.collect()
    })();
    for p in parents.unwrap_or_default() {
        let _ = cleanup_one(db, h, layout, &p, true);
    }
}
pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new(
        "AMATERAS_KANBAN_WORKSPACES_ROOT",
        InputType::Text,
        None,
    )]
};

crate::native::inputs::fields! {
    Metadata {
        artifacts,
    }
}

crate::native::inputs::required! {
    Row {
        assignee,
        branch_name,
        workspace_kind,
        workspace_path,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_escape_or_ambiguous_paths() {
        let home = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("workspace-test-{}", std::process::id()));
        fs::create_dir(&home).unwrap();
        let layout = Layout {
            boards: Boards {
                home: &home,
                delegated_child: false,
                current_override: None,
            },
            user_home: &home,
            override_root: None,
        };
        let root = layout.workspaces_root("default").unwrap();
        assert!(!layout.managed_scratch_path_info(&root).unwrap().0);
        assert!(
            layout
                .managed_scratch_path_info(&root.join("task"))
                .unwrap()
                .0
        );
        assert!(resolve(&root.join("../outside")).is_err());
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE tasks(id TEXT,workspace_path TEXT)")
            .unwrap();
        db.execute("INSERT INTO tasks VALUES('t',?)", [root.to_str().unwrap()])
            .unwrap();
        let out = anchor_relative_artifacts(
            &db,
            "t",
            &json!({"artifacts":["file","file","../outside"]}),
            None,
            &home,
        )
        .unwrap();
        assert_eq!(out["artifacts"].as_array().unwrap().len(), 2);
        assert_eq!(out["artifacts"][1], "../outside");
        #[cfg(unix)]
        {
            let other = home.join("other");
            fs::create_dir(&other).unwrap();
            std::os::unix::fs::symlink(&other, home.join("kanban")).unwrap();
            assert!(
                !layout
                    .managed_scratch_path_info(&other.join("workspaces/task"))
                    .unwrap()
                    .0
            );
        }
        fs::remove_dir_all(home).unwrap();
    }
}
