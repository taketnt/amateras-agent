//! Profile-bound SQLite RPC handler. The host supplies authorized rows and
//! explicitly decides whether this connection may modify project settings.
use super::{
    contracts::{base::Spec, projects_pets::wire::ProjectTreeSession, registry},
    method_ctx::Handler,
    project_tree,
};
use crate::{
    gateway::{
        session_contract::AuthorityRefusal,
        session_controls::{denied, invalid, text, AuthorityConnection, ControlResult},
    },
    hermes_cli::projects_db as db,
};
use rusqlite::Connection;
use serde_json::{json, Value};
pub struct Projects<'a> {
    db: &'a mut Connection,
    subject: String,
    profile: String,
    cwd: String,
    writable: bool,
    sessions: Vec<Value>,
}
fn storage<T>(r: rusqlite::Result<T>) -> ControlResult<T> {
    r.map_err(|_| AuthorityRefusal::new("project_error"))
}
impl<'a> Projects<'a> {
    pub fn new(
        db: &'a mut Connection,
        subject: &str,
        cwd: &str,
        writable: bool,
    ) -> ControlResult<Self> {
        if subject.trim().is_empty() {
            return Err(denied());
        }
        let profile = storage(db::profile(db))?;
        Ok(Self {
            db,
            profile,
            subject: subject.into(),
            cwd: cwd.into(),
            writable,
            sessions: vec![],
        })
    }
    /// Rows are supplied by the authenticated history store, never by an RPC.
    pub fn replace_sessions(&mut self, mut rows: Vec<Value>) -> ControlResult<()> {
        for row in &mut rows {
            ProjectTreeSession::MODEL
                .check(row)
                .map_err(|_| invalid())?;
            if row["profile"].as_str().is_some_and(|p| p != self.profile) {
                return Err(denied());
            }
            text(&row["id"])?;
            row["profile"] = json!(self.profile)
        }
        self.sessions = rows;
        Ok(())
    }
    fn list(&self) -> ControlResult {
        Ok(
            json!({"projects":storage(db::list_projects(self.db,true))?,"active_id":storage(db::get_active_id(self.db))?}),
        )
    }
    fn find(&self, key: &str) -> ControlResult {
        storage(db::lookup(self.db, key))?.ok_or_else(|| AuthorityRefusal::new("no_such_project"))
    }
    fn repos(&self) -> ControlResult {
        let repos = storage(db::list_discovered_repos(self.db))?
            .into_iter()
            .map(|v| json!({"root":v["root"],"label":v["label"],"last_active":v["last_seen"]}))
            .collect::<Vec<_>>();
        Ok(json!({"repos":repos}))
    }
    fn execute(&mut self, method: &str, p: &Value) -> ControlResult {
        match method {
            "projects.list" => return self.list(),
            "projects.tree" | "projects.project_sessions" => {
                return project_tree::build(
                    &storage(db::list_projects(self.db, false))?,
                    storage(db::get_active_id(self.db))?,
                    &self.sessions,
                    p,
                )
            }
            "projects.for_cwd" => {
                let cwd = p["cwd"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(&self.cwd);
                return Ok(
                    json!({"cwd":cwd,"project":storage(db::project_for_path(self.db,cwd,false))?}),
                );
            }
            "projects.discover_repos" => {
                if p["scan"] == true {
                    return Err(AuthorityRefusal::new("scan_unavailable"));
                }
                return self.repos();
            }
            "projects.record_repos" => {
                if !p["discovery_policy"].is_null()
                    || storage(db::get_discovery_policy_key(self.db))?.is_some()
                {
                    return Err(denied());
                }
                let rows = p["repos"]
                    .as_array()
                    .ok_or_else(invalid)?
                    .iter()
                    .map(|v| {
                        let path = if v.is_string() {
                            text(v)?
                        } else {
                            text(&v["root"])?
                        };
                        if !std::path::Path::new(path).is_absolute()
                            || std::path::Path::new(path).parent().is_none()
                        {
                            return Err(invalid());
                        }
                        Ok((path.to_owned(), v["label"].as_str().map(str::to_owned)))
                    })
                    .collect::<ControlResult<Vec<_>>>()?;
                storage(db::record_discovered_repos(
                    self.db, &rows, false, None, true,
                ))?;
                let mut result = self.repos()?;
                result["accepted"] = json!(true);
                return Ok(result);
            }
            "projects.create" => {
                let key = storage(db::create_project(self.db, p))?;
                if p["use"] == true {
                    storage(db::set_active(self.db, Some(&key)))?
                }
                return Ok(json!({"project":self.find(&key)?}));
            }
            "projects.set_active" if p["id"].is_null() || p["id"] == "" => {
                storage(db::set_active(self.db, None))?;
                return Ok(json!({"active_id":null}));
            }
            _ => {}
        }
        let project = self.find(text(&p["id"])?)?;
        let key = text(&project["id"])?;
        match method {
            "projects.get" => return Ok(json!({"project":project})),
            "projects.update" => {
                storage(db::update_project(self.db, key, p))?;
            }
            "projects.add_folder" => {
                storage(db::add_folder(
                    self.db,
                    key,
                    text(&p["path"])?,
                    p["label"].as_str(),
                    p["is_primary"] == true,
                ))?;
            }
            "projects.remove_folder" => {
                storage(db::remove_folder(self.db, key, text(&p["path"])?))?;
            }
            "projects.set_primary" => {
                storage(db::set_primary(self.db, key, text(&p["path"])?))?;
            }
            "projects.set_active" => {
                storage(db::set_active(self.db, Some(key)))?;
                return Ok(json!({"active_id":key}));
            }
            "projects.set_agents" => {
                let names = p["agents"]
                    .as_array()
                    .ok_or_else(invalid)?
                    .iter()
                    .map(|v| text(v).map(str::to_owned))
                    .collect::<ControlResult<Vec<_>>>()?;
                return Ok(json!({"project":storage(db::set_project_agents(self.db,key,&names))?}));
            }
            "projects.archive" => {
                storage(if p["restore"] == true {
                    db::restore_project(self.db, key)
                } else {
                    db::archive_project(self.db, key)
                })?;
                return self.list();
            }
            "projects.delete" => {
                storage(db::delete_project(self.db, key))?;
                return self.list();
            }
            _ => return Err(AuthorityRefusal::new("unknown_method")),
        }
        Ok(json!({"project":self.find(key)?}))
    }
}
impl Handler for Projects<'_> {
    fn owns(&self, _: &AuthorityConnection, _: &str) -> bool {
        false
    }
    fn accepts(&self, actor: &AuthorityConnection, method: &str) -> bool {
        actor.subject() == self.subject
            && actor.profile() == self.profile
            && method.starts_with("projects.")
            && registry::v1(method).is_some()
    }
    fn call(&mut self, actor: &AuthorityConnection, method: &str, p: &Value) -> ControlResult {
        if !self.accepts(actor, method) {
            return Err(denied());
        }
        registry::v1(method)
            .ok_or_else(invalid)?
            .check_input(p)
            .map_err(|_| invalid())?;
        let read = matches!(
            method,
            "projects.tree"
                | "projects.project_sessions"
                | "projects.list"
                | "projects.get"
                | "projects.for_cwd"
                | "projects.discover_repos"
        );
        actor.authorize(
            if read {
                "session:read"
            } else {
                "session:control"
            },
            p,
        )?;
        if !read
            && (!self.writable
                || (!actor.host_scoped()
                    && (!p["agents"].is_null() || method == "projects.set_agents")))
        {
            return Err(denied());
        }
        self.execute(method, p)
    }
}
