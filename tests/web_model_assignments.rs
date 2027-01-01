#[path = "web_settings/request.rs"]
mod support;
use amateras_agent::hermes_cli::{
    config_secret_refs::{aux_api_key_env, endpoint_api_key_env},
    web_routers::{_common::ProfileSettings, models::*, save_gate::SaveGate},
};
use serde_json::{json, Value};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
};
use support::{get, put, request, Unavailable};
const SET: &str = "model/set";
const URL: &str = "https://one.example/v1";
const KEY: &str = "example-private-value";
fn custom() -> Value {
    json!({"scope":"main","provider":"custom","model":"local-id","base_url":URL})
}
fn remote() -> Value {
    json!({"scope":"main","provider":"openrouter","model":"some/default"})
}
fn aux() -> Value {
    json!({"scope":"auxiliary","task":"vision","provider":"custom","model":"image","base_url":URL})
}
fn secret(mut body: Value) -> Value {
    body["api_key"] = json!(KEY);
    body
}
fn reference(key: &str) -> String {
    format!("${{{key}}}")
}
#[derive(Default)]
struct Catalog {
    busy: Cell<bool>,
    failed: Cell<bool>,
    reads: Cell<usize>,
}
impl ModelCatalog for Catalog {
    fn manifest(&self, refresh: bool) -> Result<Value, u16> {
        assert!(!refresh);
        self.reads.set(self.reads.get() + 1);
        if self.failed.get() {
            return Err(503);
        }
        Ok(
            json!({"providers":{"openrouter":{"models":[{"id":"some/default"},{"id":"some-contributor-v1"}]}}}),
        )
    }
    fn compatible(&self) -> bool {
        !self.busy.get()
    }
    fn plugins(&self) -> Vec<Value> {
        vec![json!({"key":"extra"}), json!({"key":"vision"})]
    }
}
struct Atomic {
    cfg: RefCell<Value>,
    keys: RefCell<BTreeMap<String, String>>,
    writes: Cell<usize>,
    failure: Cell<Option<u16>>,
    race: Cell<bool>,
}
impl Atomic {
    fn new(cfg: Value) -> Self {
        Self {
            cfg: cfg.into(),
            keys: RefCell::default(),
            writes: Cell::default(),
            failure: Cell::default(),
            race: Cell::default(),
        }
    }
}
impl ProfileSettings for Atomic {
    fn load(&self) -> Result<Value, u16> {
        Ok(self.cfg.borrow().clone())
    }
    fn replace(&self, _: &Value, _: &Value) -> Result<(), u16> {
        panic!("assignment must use the combined operation")
    }
    fn replace_with_keys(
        &self,
        previous: &Value,
        next: &Value,
        keys: &BTreeMap<String, String>,
    ) -> Result<(), u16> {
        if self.race.get() {
            self.cfg.borrow_mut()["other"] = json!("concurrent")
        }
        if &*self.cfg.borrow() != previous {
            return Err(409);
        }
        if let Some(code) = self.failure.get() {
            return Err(code);
        }
        assert!(!next.to_string().contains(KEY));
        self.cfg.replace(next.clone());
        self.keys.borrow_mut().extend(keys.clone());
        self.writes.set(self.writes.get() + 1);
        Ok(())
    }
}
fn host<'a>(settings: &'a dyn ProfileSettings, catalog: &'a Catalog) -> Models<'a> {
    Models {
        default_profile: "home",
        writable: true,
        profiles: [("home".into(), ModelProfile { settings, catalog })].into(),
    }
}
fn post(h: &Models<'_>, v: Value) -> Result<Value, u16> {
    request(h, "POST", SET, None, v)
}

mod dispatch {
    use super::*;
    #[test]
    fn readonly() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        let mut h = h;
        h.writable = false;
        assert_eq!(post(&h, remote()), Err(403));
        assert_eq!(s.writes.get(), 0)
    }
    #[test]
    fn unknown_profile() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        assert_eq!(
            request(&h, "POST", "model/set?profile=absent", None, remote()),
            Err(404)
        )
    }
    #[test]
    fn scoped_query() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        assert_eq!(
            request(
                &h,
                "POST",
                "model/set?profile=other",
                Some("home"),
                remote()
            ),
            Err(403)
        )
    }
    #[test]
    fn scoped_body() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        let mut b = remote();
        b["profile"] = json!("other");
        assert_eq!(request(&h, "POST", SET, Some("home"), b), Err(403))
    }
    #[test]
    fn all() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        let mut b = remote();
        b["profile"] = json!("all");
        assert_eq!(post(&h, b), Err(403))
    }
    #[test]
    fn body() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        let second = Atomic::new(json!({}));
        let mut h = h;
        h.profiles.insert(
            "second".into(),
            ModelProfile {
                settings: &second,
                catalog: &cat,
            },
        );
        let mut b = remote();
        b["profile"] = json!("second");
        post(&h, b).unwrap();
        assert_eq!(s.writes.get(), 0);
        assert_eq!(second.writes.get(), 1)
    }
    #[test]
    fn principal() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        let second = Atomic::new(json!({}));
        let mut h = h;
        h.profiles.insert(
            "second".into(),
            ModelProfile {
                settings: &second,
                catalog: &cat,
            },
        );
        let b = remote();
        request(&h, "POST", SET, Some("second"), b).unwrap();
        assert_eq!(s.writes.get(), 0);
        assert_eq!(second.writes.get(), 1)
    }
    #[test]
    fn query() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        let second = Atomic::new(json!({}));
        let mut h = h;
        h.profiles.insert(
            "second".into(),
            ModelProfile {
                settings: &second,
                catalog: &cat,
            },
        );
        let b = remote();
        request(&h, "POST", "model/set?profile=second", None, b).unwrap();
        assert_eq!(s.writes.get(), 0);
        assert_eq!(second.writes.get(), 1)
    }
    #[test]
    fn priority() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        let second = Atomic::new(json!({}));
        let mut h = h;
        h.profiles.insert(
            "second".into(),
            ModelProfile {
                settings: &second,
                catalog: &cat,
            },
        );
        let mut b = remote();
        b["profile"] = json!("second");
        request(&h, "POST", "model/set?profile=home", None, b).unwrap();
        assert_eq!(s.writes.get(), 0);
        assert_eq!(second.writes.get(), 1)
    }
    #[test]
    fn skew() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        cat.busy.set(true);
        assert_eq!(post(&h, remote()), Err(503));
        assert_eq!(cat.reads.get(), 0)
    }
    #[test]
    fn skew_reset() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        cat.busy.set(true);
        let mut b = aux();
        b["task"] = json!("__reset__");
        assert_eq!(post(&h, b), Err(503))
    }
    #[test]
    fn corrupt() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        s.cfg.replace(json!([]));
        assert_eq!(post(&h, aux()), Err(503))
    }
    #[test]
    fn bad_scope() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        let mut b = aux();
        b["scope"] = json!("secondary");
        assert_eq!(post(&h, b), Err(400))
    }
    #[test]
    fn normalize() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        let mut b = custom();
        b["scope"] = json!(" MAIN ");
        b["provider"] = json!(" LOCAL ");
        assert_eq!(post(&h, b).unwrap()["provider"], "custom")
    }
    #[test]
    fn scope() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        let mut b = remote();
        b.as_object_mut().unwrap().remove("scope");
        assert_eq!(post(&h, b), Err(422))
    }
    #[test]
    fn provider() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        let mut b = remote();
        b.as_object_mut().unwrap().remove("provider");
        assert_eq!(post(&h, b), Err(422))
    }
    #[test]
    fn model() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        let mut b = remote();
        b.as_object_mut().unwrap().remove("model");
        assert_eq!(post(&h, b), Err(422))
    }
    #[test]
    fn bad_provider() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        let mut b = aux();
        b["provider"] = json!([]);
        assert_eq!(post(&h, b), Err(422))
    }
    #[test]
    fn bad_model() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        let mut b = aux();
        b["model"] = json!({});
        assert_eq!(post(&h, b), Err(422))
    }
    #[test]
    fn bad_key() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        let mut b = aux();
        b["api_key"] = json!({});
        assert_eq!(post(&h, b), Err(422))
    }
    #[test]
    fn bad_task() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        let mut b = aux();
        b["task"] = json!(true);
        assert_eq!(post(&h, b), Err(422))
    }
    #[test]
    fn bad_effort() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        let mut b = aux();
        b["reasoning_effort"] = json!([]);
        assert_eq!(post(&h, b), Err(422))
    }
    #[test]
    fn bad_confirm() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        let mut b = aux();
        b["confirm_expensive_model"] = json!("maybe");
        assert_eq!(post(&h, b), Err(422))
    }
    #[test]
    fn confirm() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        let mut b = remote();
        b["model"] = json!("some-contributor-v1");
        let r = post(&h, b).unwrap();
        assert_eq!(r["confirm_required"], true);
        assert_eq!(r["ok"], false);
        assert_eq!(s.writes.get(), 0);
        assert_eq!(cat.reads.get(), 0)
    }
    #[test]
    fn confirmed() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        let mut b = remote();
        b["model"] = json!("some-contributor-v1");
        b["confirm_expensive_model"] = json!(true);
        assert_eq!(post(&h, b).unwrap()["ok"], true);
        assert_eq!(s.writes.get(), 1)
    }
    #[test]
    fn aux_confirm() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        let mut b = secret(aux());
        b["model"] = json!("some-contributor");
        let r = post(&h, b).unwrap();
        assert!(r["confirm_message"].is_string());
        assert!(!r.to_string().contains(KEY));
        assert!(s.keys.borrow().is_empty())
    }
    #[test]
    fn read_main() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        post(&h, remote()).unwrap();
        assert_eq!(get(&h, "model/info").unwrap()["model"], "some/default")
    }
    #[test]
    fn read_aux() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        post(&h, aux()).unwrap();
        assert_eq!(
            get(&h, "model/auxiliary").unwrap()["tasks"][0]["model"],
            "image"
        )
    }
    #[test]
    fn unchanged() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        post(&h, remote()).unwrap();
        post(&h, remote()).unwrap();
        assert_eq!(s.writes.get(), 1)
    }
    #[test]
    fn metadata() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        let r = post(&h, custom()).unwrap();
        assert_eq!(r["gateway_tools"], json!([]));
        assert_eq!(r["stale_aux"], json!([]))
    }
    #[test]
    fn catalog_failure() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        cat.failed.set(true);
        assert_eq!(post(&h, remote()), Err(503));
        assert_eq!(s.writes.get(), 0)
    }
    #[test]
    fn local_offline() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        cat.failed.set(true);
        post(&h, custom()).unwrap();
        assert_eq!(cat.reads.get(), 0)
    }
    #[test]
    fn aux_offline() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        cat.failed.set(true);
        post(&h, aux()).unwrap();
        assert_eq!(cat.reads.get(), 0)
    }
    #[test]
    fn unlisted() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        let mut b = remote();
        b["model"] = json!("unlisted/bogus");
        assert_eq!(post(&h, b), Err(400))
    }
    #[test]
    fn foreign_url() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        let mut b = remote();
        b["base_url"] = json!(URL);
        assert_eq!(post(&h, b), Err(400))
    }
    #[test]
    fn preset() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        let mut b = remote();
        b["model"] = json!("some/default@preset/work");
        assert_eq!(post(&h, b).unwrap()["model"], "some/default@preset/work")
    }
}

mod atomic {
    use super::*;
    #[test]
    fn main() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        let r = post(&h, secret(custom())).unwrap();
        let name = endpoint_api_key_env(URL);
        assert_eq!(s.keys.borrow()[&name], KEY);
        assert_eq!(s.cfg.borrow()["model"]["api_key"], reference(&name));
        assert!(!r.to_string().contains(KEY))
    }
    #[test]
    fn aux() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        let r = post(&h, secret(super::aux())).unwrap();
        let name = aux_api_key_env("vision");
        assert_eq!(s.keys.borrow()[&name], KEY);
        assert_eq!(
            s.cfg.borrow()["auxiliary"]["vision"]["api_key"],
            reference(&name)
        );
        assert!(!r.to_string().contains(KEY))
    }
    #[test]
    fn all() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        let mut b = secret(super::aux());
        b["task"] = json!("");
        post(&h, b).unwrap();
        assert_eq!(s.keys.borrow().len(), AUXILIARY_TASKS.len() + 1);
        assert_eq!(s.writes.get(), 1);
        assert_eq!(s.keys.borrow()[&aux_api_key_env("extra")], KEY);
    }
    #[test]
    fn rotated() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        post(&h, secret(custom())).unwrap();
        let mut b = custom();
        b["api_key"] = json!("next-secret");
        post(&h, b).unwrap();
        assert_eq!(s.keys.borrow()[&endpoint_api_key_env(URL)], "next-secret");
        assert_eq!(s.writes.get(), 2)
    }
    #[test]
    fn retarget() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        post(&h, secret(super::aux())).unwrap();
        let mut b = secret(super::aux());
        b["base_url"] = json!("https://new.example");
        post(&h, b).unwrap();
        assert_eq!(s.writes.get(), 2)
    }
    #[test]
    fn conflict() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        s.race.set(true);
        assert_eq!(post(&h, secret(custom())), Err(409));
        assert_eq!(s.load().unwrap(), json!({"other":"concurrent"}));
        assert!(s.keys.borrow().is_empty())
    }
    #[test]
    fn failure() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        s.failure.set(Some(500));
        assert_eq!(post(&h, secret(super::aux())), Err(500));
        assert_eq!(s.load().unwrap(), json!({}));
        assert!(s.keys.borrow().is_empty())
    }
    #[test]
    fn shared() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        s.cfg.replace(json!({"providers":{"second":{"key_env":endpoint_api_key_env(URL),"base_url":"https://elsewhere.example"}}}));
        assert_eq!(post(&h, secret(custom())), Err(409));
        assert_eq!(s.writes.get(), 0)
    }
    #[test]
    fn last_fails() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        s.cfg.replace(json!({"model":{"api_key":reference(&aux_api_key_env("extra")),"base_url":"https://other.example"}}));
        let mut b = secret(super::aux());
        b["task"] = json!("");
        assert_eq!(post(&h, b), Err(409));
        assert_eq!(s.writes.get(), 0);
        assert!(s.keys.borrow().is_empty())
    }
    #[test]
    fn masked() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        let mut b = custom();
        b["api_key"] = json!("***");
        assert_eq!(post(&h, b), Err(400));
        assert_eq!(s.writes.get(), 0)
    }
    #[test]
    fn preview() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        let mut b = custom();
        b["api_key"] = json!("abcd...1234");
        assert_eq!(post(&h, b), Err(400));
        assert_eq!(s.writes.get(), 0)
    }
    #[test]
    fn refused() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        let mut b = custom();
        b["api_key"] = json!("${OTHER_KEY}");
        assert_eq!(post(&h, b), Err(400));
        assert_eq!(s.writes.get(), 0)
    }
    #[test]
    fn line() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        let mut b = custom();
        b["api_key"] = json!("a\nb");
        assert_eq!(post(&h, b), Err(400));
        assert_eq!(s.writes.get(), 0)
    }
    #[test]
    fn expanded() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        let mut b = custom();
        b["api_key"] = json!("$HOME");
        assert_eq!(post(&h, b), Err(400));
        assert_eq!(s.writes.get(), 0)
    }
    #[test]
    fn redacted() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        let mut b = custom();
        b["api_key"] = json!("«redacted value»");
        assert_eq!(post(&h, b), Err(400));
        assert_eq!(s.writes.get(), 0)
    }
    #[test]
    fn no_url() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        assert_eq!(post(&h, secret(remote())), Err(400))
    }
    #[test]
    fn no_aux_url() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        let mut b = secret(super::aux());
        b["base_url"] = json!("");
        assert_eq!(post(&h, b), Err(400))
    }
    #[test]
    fn reset() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        let mut b = secret(super::aux());
        b["task"] = json!("__reset__");
        post(&h, b).unwrap();
        assert!(s.keys.borrow().is_empty())
    }
}

mod named {
    use super::*;
    #[test]
    fn implicit() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        s.cfg.replace(json!({"providers":{"demo":{"base_url":URL,"models":["local-id"],"key_env":"DEMO_KEY"}}}));
        let mut b = custom();
        b["provider"] = json!("demo");
        b["base_url"] = json!("");
        assert_eq!(post(&h, b).unwrap()["base_url"], URL)
    }
    #[test]
    fn different() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        s.cfg.replace(json!({"providers":{"demo":{"base_url":URL,"models":["local-id"],"key_env":"DEMO_KEY"}}}));
        let mut b = custom();
        b["provider"] = json!("demo");
        b["base_url"] = json!("https://elsewhere.example");
        assert_eq!(post(&h, b), Err(400))
    }
    #[test]
    fn matching() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        s.cfg.replace(json!({"providers":{"demo":{"base_url":URL,"models":["local-id"],"key_env":"DEMO_KEY"}}}));
        let mut b = custom();
        b["provider"] = json!("demo");
        post(&h, b).unwrap();
        assert_eq!(s.cfg.borrow()["model"]["key_env"], "DEMO_KEY");
    }
    #[test]
    fn unknown() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        s.cfg.replace(json!({"providers":{"demo":{"base_url":URL,"models":["local-id"],"key_env":"DEMO_KEY"}}}));
        let mut b = custom();
        b["provider"] = json!("demo");
        b["provider"] = json!("missing");
        assert_eq!(post(&h, b), Err(400))
    }
    #[test]
    fn unlisted() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        s.cfg.replace(json!({"providers":{"demo":{"base_url":URL,"models":["local-id"],"key_env":"DEMO_KEY"}}}));
        let mut b = custom();
        b["provider"] = json!("demo");
        b["model"] = json!("other");
        assert_eq!(post(&h, b), Err(400))
    }
    #[test]
    fn legacy() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        s.cfg.replace(json!({"providers":{"demo":{"base_url":URL,"models":["local-id"],"key_env":"DEMO_KEY"}}}));
        let mut b = custom();
        b["provider"] = json!("demo");
        s.cfg.replace(json!({"custom_providers":[{"name":"Demo","url":URL,"model":"local-id","keyEnv":"LEGACY_KEY"}]}));
        post(&h, b).unwrap();
        assert_eq!(s.cfg.borrow()["model"]["key_env"], "LEGACY_KEY");
    }
    #[test]
    fn different_custom() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        s.cfg.replace(json!({"providers":{"demo":{"base_url":URL,"models":["local-id"],"key_env":"DEMO_KEY"}}}));
        let mut b = custom();
        b["provider"] = json!("demo");
        s.cfg.replace(json!({"providers":{"custom":{"base_url":"https://another.example","key_env":"FOREIGN"}}}));
        b["provider"] = json!("custom");
        post(&h, b).unwrap();
        assert!(!s.cfg.borrow()["model"].to_string().contains("FOREIGN"))
    }
    #[test]
    fn new_key() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        s.cfg.replace(json!({"providers":{"demo":{"base_url":URL,"models":["local-id"],"key_env":"DEMO_KEY"}}}));
        let mut b = custom();
        b["provider"] = json!("demo");
        post(&h, secret(b)).unwrap();
        assert!(s.cfg.borrow()["model"].get("key_env").is_none())
    }
    #[test]
    fn aux_match() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        s.cfg.replace(json!({"providers":{"demo":{"base_url":URL,"models":["local-id"],"key_env":"DEMO_KEY"}}}));
        let mut b = custom();
        b["provider"] = json!("demo");
        b["scope"] = json!("auxiliary");
        b["task"] = json!("vision");
        post(&h, b).unwrap();
        assert_eq!(s.cfg.borrow()["auxiliary"]["vision"]["provider"], "demo");
    }
    #[test]
    fn aux_mismatch() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        s.cfg.replace(json!({"providers":{"demo":{"base_url":URL,"models":["local-id"],"key_env":"DEMO_KEY"}}}));
        let mut b = custom();
        b["provider"] = json!("demo");
        b["scope"] = json!("auxiliary");
        b["base_url"] = json!("https://outside.example");
        assert_eq!(post(&h, b), Err(400))
    }
}

mod stores {
    use super::*;
    #[test]
    fn managed() {
        let c = Catalog::default();
        assert_eq!(post(&host(&Unavailable(409), &c), remote()), Err(409))
    }
    #[test]
    fn load() {
        let c = Catalog::default();
        assert_eq!(post(&host(&Unavailable(503), &c), remote()), Err(503))
    }
    #[test]
    fn save() {
        let c = Catalog::default();
        assert_eq!(post(&host(&Unavailable(500), &c), remote()), Err(500))
    }
    #[test]
    fn unsupported() {
        let c = Catalog::default();
        let store = SaveGate::new(json!({}));
        assert_eq!(post(&host(&store, &c), secret(custom())), Err(403));
        assert_eq!(store.load().unwrap(), json!({}))
    }
    #[test]
    fn plain() {
        let c = Catalog::default();
        let store = SaveGate::new(json!({}));
        post(&host(&store, &c), custom()).unwrap();
        assert_eq!(store.load().unwrap()["model"]["default"], "local-id")
    }
    #[test]
    fn readonly() {
        let c = Catalog::default();
        let mut h = host(&Unavailable(500), &c);
        h.writable = false;
        assert_eq!(put(&h, "model/moa", json!({})), Err(403))
    }
}

mod alias_checks {
    use super::*;
    #[test]
    fn camel_case() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        let name = endpoint_api_key_env(URL);
        s.cfg.replace(
            json!({"providers":{"old":{"keyEnv":name,"baseUrl":"https://elsewhere.example"}}}),
        );
        assert_eq!(post(&h, secret(custom())), Err(409))
    }
    #[test]
    fn nested() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        let name = endpoint_api_key_env(URL);
        s.cfg.replace(json!({"fallback_model":[{"route":{"apiKey":reference(&name),"url":"https://elsewhere.example"}}]}));
        assert_eq!(post(&h, secret(custom())), Err(409))
    }
    #[test]
    fn unbound() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        let name = endpoint_api_key_env(URL);
        s.cfg.replace(json!({"delegation":{"api_key_env":name}}));
        assert_eq!(post(&h, secret(custom())), Err(409))
    }
    #[test]
    fn ambiguous() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        let name = endpoint_api_key_env(URL);
        s.cfg.replace(json!({"providers":{"old":{"apiKeyEnv":name,"base_url":URL,"baseUrl":"https://other.example"}}}));
        assert_eq!(post(&h, secret(custom())), Err(409))
    }
    #[test]
    fn matching() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        let name = endpoint_api_key_env(URL);
        s.cfg
            .replace(json!({"providers":{"old":{"keyEnv":name,"baseUrl":URL}}}));
        post(&h, secret(custom())).unwrap();
        assert_eq!(s.writes.get(), 1)
    }
}

mod catalog_guard {
    use super::*;
    #[test]
    fn empty() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        s.cfg
            .replace(json!({"providers":{"demo":{"base_url":URL}}}));
        let mut b = custom();
        b["provider"] = json!("demo");
        assert_eq!(post(&h, b), Err(400));
        assert_eq!(s.writes.get(), 0)
    }
    #[test]
    fn case_sensitive() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        let mut b = remote();
        b["model"] = json!("SOME/DEFAULT");
        assert_eq!(post(&h, b), Err(400))
    }
    #[test]
    fn confirmed_unknown() {
        let s = Atomic::new(json!({}));
        let cat = Catalog::default();
        let h = host(&s, &cat);
        let mut b = remote();
        b["model"] = json!("missing-contributor");
        b["confirm_expensive_model"] = json!(true);
        assert_eq!(post(&h, b), Err(400));
        assert_eq!(s.writes.get(), 0)
    }
}
