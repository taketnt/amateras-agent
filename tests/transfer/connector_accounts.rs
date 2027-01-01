use super::{
    client::{link, rpc, AuthorityConnection, Host},
    fixture::{json, Value},
};
pub use amateras_agent::tui_gateway::methods_connectors_account::{
    Access, Failure, WithConnectorAccounts,
};
use amateras_agent::{
    tools::connectors::gateway::config::ConfigStore,
    tui_gateway::methods_connectors_account::{AccountHost, Reply, Scope},
};
use std::cell::Cell;

pub const CATALOG: &str = "connectors.catalog";
pub const ACCOUNTS: &str = "connectors.accounts";
pub const RENAME: &str = "connectors.accounts.rename";
pub const REMOVE: &str = "connectors.accounts.remove";
pub const TOOLS: &str = "connectors.tools";
pub const GET: &str = "connectors.policy.get";
pub const SET: &str = "connectors.policy.set";
pub const REV: &str = "01ARZ3NDEKTSV4RRFFQ69G5FAV";
pub const NEXT: &str = "01ARZ3NDEKTSV4RRFFQ69G5FAW";

pub fn account(key: &str, connector: &str, alias: &str) -> Value {
    json!({"connectionId":key,"connector":connector,"alias":alias,"createdAt":"2026","updatedAt":"2027",
        "label":"Personal","status":"active","active":true,"token":"PRIVATE","secret":"PRIVATE"})
}
pub fn effective() -> Value {
    json!({"version":1,"revision":REV,"issued_at_ms":42,"mode":"unrestricted"})
}
pub fn policy(body: Value) -> Value {
    json!({"layers":[{"kind":"org","revision":REV,"body":{"mode":"unrestricted"}},
        {"kind":"role","revision":REV,"body":{"mode":"deny-all"}},
        {"kind":"member","revision":REV,"body":body}],"effective":effective()})
}

pub struct Owner {
    pub access: Access,
    pub mode: &'static str,
    pub rows: Vec<Value>,
    pub policy: Value,
    pub config: Value,
    pub checks: Cell<usize>,
    pub reads: Cell<usize>,
    pub changes: Vec<Value>,
    pub queries: Vec<(String, bool)>,
    pub revoke_at: usize,
    pub attempts: usize,
    pub version: Cell<usize>,
    pub refusal: Option<Failure>,
}
pub fn owner() -> Owner {
    Owner {
        access: Access::Member,
        mode: "",
        rows: vec![
            account("a", "mail", "first"),
            account("b", "mail", "second"),
            account("c", "drive", "third"),
        ],
        policy: policy(json!({"mode":"unrestricted"})),
        config: json!({"tools":{"connectors":{"enabled":true,"disabled_connectors":["drive"]}}}),
        checks: Cell::new(0),
        reads: Cell::new(0),
        changes: vec![],
        queries: vec![],
        revoke_at: usize::MAX,
        attempts: 0,
        version: Cell::new(0),
        refusal: None,
    }
}
impl Owner {
    pub fn request(&mut self, m: &str, p: Value) -> Value {
        let mut host = Host::default();
        let mut layer = WithConnectorAccounts {
            host: &mut host,
            owner: self,
        };
        let r = rpc(&mut link(), &mut layer, m, p);
        assert!(!r.to_string().contains("PRIVATE"));
        r
    }
    pub fn ok(&mut self, m: &str, p: Value) -> Value {
        let result = self.request(m, p);
        assert!(result.get("result").is_some(), "{m}: {result}");
        result["result"].clone()
    }
    pub fn err(&mut self, m: &str, p: Value, code: i32, reason: &str) {
        let r = self.request(m, p);
        assert_eq!(r["error"]["code"], code, "{m}: {r}");
        assert_eq!(r["error"]["data"]["reason"], reason);
    }
    fn read_count(&self) {
        self.reads.set(self.reads.get() + 1);
    }
}
impl ConfigStore for Owner {
    type Version = usize;
    fn read(&self) -> Result<(usize, Value), String> {
        self.version.set(self.version.get() + 1);
        Ok((self.version.get(), self.config.clone()))
    }
    fn patch(&mut self, version: usize, change: Value) -> Result<bool, String> {
        self.attempts += 1;
        assert_eq!(self.version.get(), version);
        if self.mode == "retry" && version == 1 {
            self.config["tools"]["connectors"]["disabled_connectors"] = json!(["another"]);
            return Ok(false);
        }
        if self.mode == "busy" {
            return Ok(false);
        }
        if self.mode == "store_error" {
            return Err("PRIVATE".into());
        }
        self.changes.push(change);
        Ok(true)
    }
}
impl AccountHost for Owner {
    fn scope(&self, a: &AuthorityConnection) -> Result<Scope, Failure> {
        assert_eq!(a.profile(), "work");
        assert_eq!(a.subject(), "owner");
        self.checks.set(self.checks.get() + 1);
        if self.mode == "denied" {
            return Err(Failure::OrganizationDenied);
        }
        Ok(Scope {
            generation: u64::from(self.checks.get() >= self.revoke_at),
            access: self.access,
        })
    }
    fn catalog(&self, access: Access) -> Result<Vec<Value>, Failure> {
        assert_eq!(access == Access::Member, self.access == Access::Member);
        self.read_count();
        let mut row = json!({"slug":"mail","name":"Mail","description":"Inbox","category":"email","logo_url":"https://image.example/logo","key":"PRIVATE"});
        match self.mode {
            "unsafe" => row["logo_url"] = json!("https://image.example/logo?token=PRIVATE"),
            "duplicate" => return Ok(vec![row.clone(), row]),
            "invalid" => row["name"] = json!(4),
            _ => {}
        }
        Ok(vec![row])
    }
    fn accounts(&self) -> Result<Vec<Value>, Failure> {
        self.read_count();
        Ok(self.rows.clone())
    }
    fn tools(&mut self, key: &str, refresh: bool) -> Reply {
        self.queries.push((key.into(), refresh));
        let tool = json!({"slug":"MAIL_READ","name":"Read","description":"Inbox","facet":"read","hints":["safe"],"categories":["list"],"no_auth":false,"deprecated":false,"access_token":"PRIVATE"});
        let mut data = json!({"connector":key,"toolkit_version":"1","etag":"abc","fetched_at":12.5,"source":if refresh{"revalidated"}else{"cache"},"stale":false,"tools":[tool],"raw":"PRIVATE"});
        match self.mode {
            "foreign" => data["connector"] = json!("other"),
            "duplicate" => data["tools"] = json!([tool, tool]),
            "invalid" => data["tools"][0]["facet"] = json!("other"),
            _ => {}
        }
        Ok(data)
    }
    fn rename(&mut self, _: Scope, key: &str, alias: &str) -> Reply {
        if let Some(e) = self.refusal {
            return Err(e);
        }
        let row = self
            .rows
            .iter_mut()
            .find(|r| r["connectionId"] == key)
            .unwrap();
        row["alias"] = json!(alias);
        self.changes.push(json!([key, alias]));
        if self.mode == "foreign" {
            return Ok(account("other", "mail", alias));
        }
        Ok(row.clone())
    }
    fn remove(&mut self, _: Scope, key: &str) -> Reply {
        if let Some(e) = self.refusal {
            return Err(e);
        }
        let i = self
            .rows
            .iter()
            .position(|r| r["connectionId"] == key)
            .unwrap();
        let row = self.rows.remove(i);
        self.changes.push(json!([key]));
        Ok(
            json!({"connectionId":key,"connector":row["connector"],"status":if self.mode=="invalid"{"active"}else{"removed"},"secret":"PRIVATE"}),
        )
    }
    fn policy(&self) -> Reply {
        self.read_count();
        Ok(self.policy.clone())
    }
    fn write_member(&mut self, _: Scope, patch: &Value) -> Reply {
        if let Some(e) = self.refusal {
            return Err(e);
        }
        self.changes.push(patch.clone());
        if self.mode == "invalid" {
            return Ok(json!({"revision":NEXT,"auth":"PRIVATE"}));
        }
        Ok(json!({"revision":NEXT,"effective":effective()}))
    }
}
