//! Profile-scoped account management over an explicitly installed local host.
//! No authentication, network discovery or guest creation on reads.
use super::{contracts::registry::v1, method_ctx::Handler};
use crate::{
    gateway::session_controls::AuthorityConnection,
    tools::connectors::{
        gateway::config::{set_connector_allowed, ConfigStore},
        portal::policy::{compose_connector_write, compose_tools_write, member_allows, valid_slug},
    },
};
use serde_json::{json, Value};
use std::collections::BTreeSet;

const CATALOG: &str = "connectors.catalog";
const ACCOUNTS: &str = "connectors.accounts";
const RENAME: &str = "connectors.accounts.rename";
const REMOVE: &str = "connectors.accounts.remove";
const TOOLS: &str = "connectors.tools";
const GET: &str = "connectors.policy.get";
const SET: &str = "connectors.policy.set";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    Unmounted,
    Forbidden,
    NotOwner,
    Invalid,
    InvalidPolicy,
    PolicyConflict,
    OrganizationRequired,
    OrganizationDenied,
    AliasTaken,
    MissingAccount,
    MissingConnector,
    Catalog,
    Tools,
    Accounts,
    Policy,
}
impl Failure {
    pub(super) fn public(self) -> (i32, &'static str) {
        match self {
            Self::Unmounted => (-32601, "unknown_method"),
            Self::Forbidden => (4030, "forbidden_scope"),
            Self::NotOwner => (4001, "not_owner"),
            Self::Invalid => (4000, "invalid_params"),
            Self::InvalidPolicy => (4000, "invalid_policy"),
            Self::PolicyConflict => (4090, "policy_conflict"),
            Self::OrganizationRequired => (4090, "org_required"),
            Self::OrganizationDenied => (4030, "org_access_denied"),
            Self::AliasTaken => (4090, "alias_taken"),
            Self::MissingAccount => (4041, "connection_not_found"),
            Self::MissingConnector => (4041, "connector_not_found"),
            Self::Catalog => (5034, "catalog_unavailable"),
            Self::Tools => (5034, "tools_unavailable"),
            Self::Accounts => (5034, "accounts_unavailable"),
            Self::Policy => (5034, "policy_unavailable"),
        }
    }
}
pub type Reply = Result<Value, Failure>;
pub(super) fn capability(method: &str) -> Option<&'static str> {
    match method {
        CATALOG | ACCOUNTS | TOOLS | GET => Some("session:read"),
        RENAME | REMOVE | SET => Some("session:control"),
        _ => None,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Public,
    Member,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Scope {
    pub generation: u64,
    pub access: Access,
}

/// All data and the configuration store must belong to the authenticated
/// actor's current profile. The host must guard each write against changes
/// of ownership and compare the supplied revision before a member write.
pub trait AccountHost: ConfigStore {
    fn scope(&self, actor: &AuthorityConnection) -> Result<Scope, Failure>;
    fn catalog(&self, access: Access) -> Result<Vec<Value>, Failure>;
    fn accounts(&self) -> Result<Vec<Value>, Failure>;
    fn tools(&mut self, slug: &str, refresh: bool) -> Reply;
    fn rename(&mut self, scope: Scope, id: &str, alias: &str) -> Reply;
    fn remove(&mut self, scope: Scope, id: &str) -> Reply;
    fn policy(&self) -> Reply;
    fn write_member(&mut self, scope: Scope, patch: &Value) -> Reply;
}

pub struct WithConnectorAccounts<'a, H, O> {
    pub host: &'a mut H,
    pub owner: &'a mut O,
}

fn checked(method: &str, result: Value) -> Reply {
    v1(method)
        .ok_or(Failure::Unmounted)?
        .check_output(&result)
        .map_err(|_| match method {
            CATALOG => Failure::Catalog,
            TOOLS => Failure::Tools,
            GET | SET => Failure::Policy,
            _ => Failure::Accounts,
        })?;
    Ok(result)
}

fn fields(row: &Value, keys: &[&str]) -> Value {
    let mut out = json!({});
    for key in keys {
        if let Some(value) = row.get(*key) {
            out[*key] = value.clone();
        }
    }
    out
}
fn slug(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| valid_slug(s))
}
fn id(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| {
        !s.is_empty() && s.len() <= 1024 && s.trim() == *s && !s.chars().any(char::is_control)
    })
}

fn account(raw: &Value) -> Reply {
    let mut row = fields(
        raw,
        &[
            "connector",
            "status",
            "label",
            "alias",
            "active",
            "disabled",
        ],
    );
    for (key, source) in [
        ("connection_id", "connectionId"),
        ("created_at", "createdAt"),
        ("updated_at", "updatedAt"),
        ("status_reason", "statusReason"),
    ] {
        row[key] = raw[source].clone();
    }
    if raw.get("disabled").is_none() {
        row["disabled"] = json!(false);
    }
    if id(&row["connection_id"]).is_none() || slug(&row["connector"]).is_none() {
        return Err(Failure::Accounts);
    }
    checked(RENAME, row)
}

fn accounts(owner: &impl AccountHost, filter: Option<&str>) -> Result<Vec<Value>, Failure> {
    let mut ids = BTreeSet::new();
    let mut rows = Vec::new();
    for raw in owner.accounts()? {
        let row = account(&raw)?;
        if !ids.insert(
            row["connection_id"]
                .as_str()
                .ok_or(Failure::Accounts)?
                .to_owned(),
        ) {
            return Err(Failure::Accounts);
        }
        if filter.is_none_or(|key| row["connector"] == key) {
            rows.push(row);
        }
    }
    Ok(rows)
}

fn catalog(owner: &impl AccountHost, access: Access) -> Reply {
    let mut rows = Vec::new();
    let mut seen = BTreeSet::new();
    for raw in owner.catalog(access)? {
        let key = slug(&raw["slug"]).ok_or(Failure::Catalog)?;
        if !seen.insert(key.to_owned()) {
            return Err(Failure::Catalog);
        }
        let mut row = fields(
            &raw,
            &["slug", "name", "description", "category", "logo_url"],
        );
        if let Some(url) = row["logo_url"].as_str() {
            if !url.starts_with("https://")
                || crate::tools::mcp::errors::validate_remote_mcp_url("", url).is_err()
            {
                row["logo_url"] = Value::Null;
            }
        }
        rows.push(row);
    }
    Ok(json!({"connectors":rows}))
}

fn listing(owner: &mut impl AccountHost, p: &Value) -> Reply {
    let key = slug(&p["slug"]).ok_or(Failure::MissingConnector)?;
    let source = owner.tools(key, p["refresh"] == true)?;
    if source["connector"] != key {
        return Err(Failure::Tools);
    }
    let mut result = fields(
        &source,
        &[
            "connector",
            "toolkit_version",
            "etag",
            "fetched_at",
            "source",
            "stale",
        ],
    );
    let mut rows = Vec::new();
    let mut seen = BTreeSet::new();
    for row in source["tools"].as_array().ok_or(Failure::Tools)? {
        let name = id(&row["slug"]).ok_or(Failure::Tools)?;
        if !seen.insert(name) {
            return Err(Failure::Tools);
        }
        rows.push(fields(
            row,
            &[
                "slug",
                "name",
                "description",
                "facet",
                "hints",
                "categories",
                "no_auth",
                "deprecated",
            ],
        ));
    }
    result["tools"] = Value::Array(rows);
    Ok(result)
}

fn current(
    owner: &impl AccountHost,
    a: &AuthorityConnection,
    expected: Scope,
) -> Result<(), Failure> {
    if owner.scope(a)? != expected {
        return Err(Failure::NotOwner);
    }
    Ok(())
}

fn edit_account(
    owner: &mut impl AccountHost,
    a: &AuthorityConnection,
    scope: Scope,
    method: &str,
    p: &Value,
) -> Reply {
    let key = id(&p["connection_id"]).ok_or(Failure::Invalid)?;
    let rows = accounts(owner, None)?;
    let existing = rows
        .iter()
        .find(|r| r["connection_id"] == key)
        .ok_or(Failure::MissingAccount)?;
    current(owner, a, scope)?;
    if method == REMOVE {
        let raw = owner.remove(scope, key)?;
        if raw["connectionId"] != key || raw["connector"] != existing["connector"] {
            return Err(Failure::Accounts);
        }
        return Ok(
            json!({"connection_id":key,"connector":existing["connector"],"status":raw["status"]}),
        );
    }
    let alias = p["alias"].as_str().ok_or(Failure::Invalid)?;
    if rows.iter().any(|row| {
        row["connection_id"] != key
            && row["connector"] == existing["connector"]
            && row["alias"] == alias
    }) {
        return Err(Failure::AliasTaken);
    }
    let row = account(&owner.rename(scope, key, alias)?)?;
    if row["connection_id"] != key
        || row["connector"] != existing["connector"]
        || row["alias"] != alias
    {
        return Err(Failure::Accounts);
    }
    Ok(row)
}

fn policy(owner: &impl AccountHost) -> Reply {
    let result = checked(GET, owner.policy()?)?;
    let mut kinds = BTreeSet::new();
    for layer in result["layers"].as_array().ok_or(Failure::Policy)? {
        if !kinds.insert(layer["kind"].as_str().ok_or(Failure::Policy)?) {
            return Err(Failure::Policy);
        }
    }
    Ok(result)
}

// Recheck the claimed generation for each retry made by set_connector_allowed.
struct Guarded<'a, O> {
    owner: &'a mut O,
    actor: &'a AuthorityConnection,
    scope: Scope,
}
impl<O: AccountHost> ConfigStore for Guarded<'_, O> {
    type Version = O::Version;
    fn read(&self) -> Result<(Self::Version, Value), String> {
        current(self.owner, self.actor, self.scope).map_err(|_| "not_owner")?;
        self.owner.read()
    }
    fn patch(&mut self, v: Self::Version, change: Value) -> Result<bool, String> {
        current(self.owner, self.actor, self.scope).map_err(|_| "not_owner")?;
        self.owner.patch(v, change)
    }
}

fn update_policy<O: AccountHost>(
    owner: &mut O,
    a: &AuthorityConnection,
    scope: Scope,
    p: &Value,
) -> Reply {
    let change = &p["change"];
    let key = slug(&change["connector"]).ok_or(Failure::InvalidPolicy)?;
    let snapshot = policy(owner)?;
    let layer = snapshot["layers"]
        .as_array()
        .ok_or(Failure::Policy)?
        .iter()
        .find(|row| row["kind"] == "member");
    let body = layer.map(|row| &row["body"]);
    let revision = layer.map_or(&p["expected_revision"], |row| &row["revision"]);
    let enabled = change["enabled"].as_bool();
    let write = match enabled {
        None => Some(
            compose_tools_write(
                body,
                key,
                change["disabled_tools"]
                    .as_array()
                    .ok_or(Failure::InvalidPolicy)?,
            )
            .map_err(|_| Failure::InvalidPolicy)?,
        ),
        Some(true) if !member_allows(body, key).map_err(|_| Failure::InvalidPolicy)? => {
            Some(compose_connector_write(body, key, true).map_err(|_| Failure::InvalidPolicy)?)
        }
        _ => None,
    };
    let result = if let Some(mut patch) = write {
        if revision != &p["expected_revision"] {
            return Err(Failure::PolicyConflict);
        }
        patch["expectedRevision"] = revision.clone();
        current(owner, a, scope)?;
        checked(SET, owner.write_member(scope, &patch)?)?
    } else {
        checked(
            SET,
            json!({"revision":revision,"effective":snapshot["effective"]}),
        )?
    };
    // A failed member update must never clear the profile's opt-out.
    if let Some(allowed) = enabled {
        current(owner, a, scope)?;
        let mut store = Guarded {
            owner,
            actor: a,
            scope,
        };
        if set_connector_allowed(&mut store, key, allowed).is_err() {
            current(owner, a, scope)?;
            return Err(Failure::Policy);
        }
    }
    Ok(result)
}

impl<H: Handler, O: AccountHost> Handler for WithConnectorAccounts<'_, H, O> {
    super::method_ctx::mounted!(host);
    fn connector_account(&mut self, a: &AuthorityConnection, method: &str, p: &Value) -> Reply {
        let cap = capability(method).ok_or(Failure::Unmounted)?;
        a.authorize("session:read", p)
            .and_then(|_| a.authorize(cap, p))
            .map_err(|_| Failure::Forbidden)?;
        v1(method)
            .ok_or(Failure::Unmounted)?
            .check_input(p)
            .map_err(|_| Failure::Invalid)?;
        let scope = self.owner.scope(a)?;
        let result = match method {
            CATALOG => catalog(self.owner, scope.access)?,
            ACCOUNTS if scope.access == Access::Public => json!({"accounts":[]}),
            _ if scope.access != Access::Member => return Err(Failure::Forbidden),
            ACCOUNTS => json!({"accounts":accounts(self.owner,p["connector"].as_str())?}),
            RENAME | REMOVE => edit_account(self.owner, a, scope, method, p)?,
            TOOLS => listing(self.owner, p)?,
            GET => policy(self.owner)?,
            SET => update_policy(self.owner, a, scope, p)?,
            _ => return Err(Failure::Unmounted),
        };
        current(self.owner, a, scope)?;
        checked(method, result)
    }
}
