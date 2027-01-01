#[path = "web_settings/request.rs"]
mod support;
use amateras_agent::{
    approval::write_approval::{stage_write, MEMORY},
    hermes_cli::web_routers::{_common::ProfileSettings, memory_pending::*},
    tools::memory_tool_store::{LiveEntries, MemoryPlan},
};
use serde_json::{json, Value};
use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};
use support::{get, put, request, Unavailable};
const ROOT: &str = "memory/pending";
#[derive(Default)]
struct Store {
    home: PathBuf,
    entries: RefCell<Vec<String>>,
    commits: Cell<usize>,
    blocked: Cell<bool>,
    offline: Cell<bool>,
    denied: Cell<bool>,
    locked: Cell<bool>,
}
impl Store {
    fn new() -> Self {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tmp");
        std::fs::create_dir_all(&dir).unwrap();
        let home = dir.join(format!(
            "memory-review-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&home).unwrap();
        Self {
            home,
            ..Default::default()
        }
    }
    fn stage(&self, p: Value) -> String {
        stage_write(&self.home, MEMORY, &p, "summary", "").unwrap()["id"]
            .as_str()
            .unwrap()
            .into()
    }
    fn add(&self, s: &str) -> String {
        self.stage(json!({"target":"memory","action":"add","content":s}))
    }
    fn host(&self) -> MemoryReview<'_> {
        MemoryReview {
            profiles: [("home".into(), self as &dyn ReviewStore)].into(),
            default_profile: "home",
            writable: true,
        }
    }
}
struct Lease<'a>(&'a Store);
impl ReviewStore for Store {
    fn acquire(&self) -> Result<Box<dyn Review + '_>, u16> {
        if self.locked.get() {
            Err(409)
        } else {
            Ok(Box::new(Lease(self)))
        }
    }
}
impl Review for Lease<'_> {
    fn home(&self) -> &Path {
        &self.0.home
    }
    fn enabled(&self) -> bool {
        true
    }
    fn entries(&self, _: &str) -> Result<Vec<String>, u16> {
        if self.0.offline.get() {
            Err(503)
        } else {
            Ok(self.0.entries.borrow().clone())
        }
    }
    fn limit(&self, target: &str) -> Option<usize> {
        (target == "memory").then_some(40)
    }
    fn authorize_record(&self, _: &Value, _: bool) -> bool {
        !self.0.denied.get()
    }
    fn receipt(&self, _: &Value) -> Option<Value> {
        None
    }
    fn commit(&self, _: &Value, before: &[String], p: &MemoryPlan) -> Result<Value, String> {
        if self.0.blocked.get() {
            return Err("conflict".into());
        }
        assert_eq!(self.0.entries.borrow().as_slice(), before);
        self.0.commits.set(self.0.commits.get() + 1);
        self.0.entries.replace(p.entries.clone());
        Ok(json!({"cron_warning":"notice"}))
    }
}
fn post(h: &MemoryReview<'_>, id: &str, action: &str, body: Value) -> Result<Value, u16> {
    request(h, "POST", &format!("{ROOT}/{id}/{action}"), None, body)
}
fn approve(h: &MemoryReview<'_>, id: &str) -> Value {
    post(h, id, "approve", Value::Null).unwrap()
}
fn cleanup(s: &Store) {
    std::fs::remove_dir_all(&s.home).unwrap()
}

mod selection {
    use super::*;
    #[test]
    fn empty() {
        assert_eq!(Selection::parse("", &Value::Null), Err(400))
    }
    #[test]
    fn short() {
        assert_eq!(Selection::parse("bad", &Value::Null), Err(400))
    }
    #[test]
    fn long() {
        assert_eq!(Selection::parse("a12345678", &Value::Null), Err(400))
    }
    #[test]
    fn capital() {
        assert_eq!(Selection::parse("A0123456", &Value::Null), Err(400))
    }
    #[test]
    fn traversal() {
        assert_eq!(Selection::parse("../abcde", &Value::Null), Err(400))
    }
    #[test]
    fn digit() {
        assert_eq!(Selection::parse("１２３４５６７８", &Value::Null), Err(400))
    }
    #[test]
    fn space() {
        assert_eq!(Selection::parse("abcd123 ", &Value::Null), Err(400))
    }
    #[test]
    fn newline() {
        assert_eq!(Selection::parse("1234567\n", &Value::Null), Err(400))
    }
    #[test]
    fn letter() {
        assert_eq!(Selection::parse("abcdefgh", &Value::Null), Err(400))
    }
    #[test]
    fn invalid() {
        assert_eq!(Selection::parse("*", &Value::Null), Err(400))
    }
    #[test]
    fn all() {
        assert_eq!(Selection::parse("ALL", &json!({})), Ok(Selection::All))
    }
    #[test]
    fn null_ids() {
        assert_eq!(
            Selection::parse("all", &json!({"ids":null})),
            Ok(Selection::All)
        )
    }
    #[test]
    fn none() {
        assert_eq!(
            Selection::parse("all", &json!({"ids":[]})),
            Ok(Selection::Reviewed(vec![]))
        )
    }
    #[test]
    fn ignore() {
        assert_eq!(
            Selection::parse("aabbccdd", &json!({"ids":["x"]})),
            Ok(Selection::One("aabbccdd".into()))
        )
    }
    #[test]
    fn order() {
        assert_eq!(
            Selection::parse("All", &json!({"ids":["baad0000","aaaaaaaa","baad0000"]})),
            Ok(Selection::Reviewed(vec![
                "baad0000".into(),
                "aaaaaaaa".into()
            ]))
        )
    }
    #[test]
    fn unknown() {
        assert_eq!(Selection::One("00000000".into()).targets(vec![]), Err(404))
    }
    #[test]
    fn missing() {
        assert!(Selection::Reviewed(vec!["aaaa0000".into()])
            .targets(vec![])
            .unwrap()
            .is_empty())
    }
    #[test]
    fn bad_list() {
        assert_eq!(Selection::parse("all", &json!({"ids":1})), Err(422))
    }
    #[test]
    fn bad_member() {
        assert_eq!(
            Selection::parse("all", &json!({"ids":["abcd0000","all"]})),
            Err(400)
        )
    }
}

mod items {
    use super::*;
    #[test]
    fn empty() {
        let item =
            |r: Value| review_item(&r, &mut LiveEntries::default(), |_| Ok(vec!["live".into()]));
        let v = item(Value::Null);
        assert_eq!(v["origin"], "foreground");
        assert_eq!(v["target"], "memory");
        assert_eq!(v["unpinned"], true)
    }
    #[test]
    fn origin() {
        let item =
            |r: Value| review_item(&r, &mut LiveEntries::default(), |_| Ok(vec!["live".into()]));
        assert_eq!(item(json!({"origin":"auto"}))["origin"], "auto")
    }
    #[test]
    fn date() {
        let item =
            |r: Value| review_item(&r, &mut LiveEntries::default(), |_| Ok(vec!["live".into()]));
        assert_eq!(item(json!({"created_at":2.5}))["created_at"], 2.5)
    }
    #[test]
    fn date_invalid() {
        let item =
            |r: Value| review_item(&r, &mut LiveEntries::default(), |_| Ok(vec!["live".into()]));
        assert_eq!(item(json!({"created_at":"x"}))["created_at"], 0.0)
    }
    #[test]
    fn summary() {
        let item =
            |r: Value| review_item(&r, &mut LiveEntries::default(), |_| Ok(vec!["live".into()]));
        assert_eq!(item(json!({"summary":["a","b"]}))["summary"], "a\nb")
    }
    #[test]
    fn stale() {
        let item =
            |r: Value| review_item(&r, &mut LiveEntries::default(), |_| Ok(vec!["live".into()]));
        assert_eq!(
            item(json!({"payload":{"action":"remove","matched_entry":"x"}}))["stale"],
            true
        )
    }
    #[test]
    fn pinned() {
        let item =
            |r: Value| review_item(&r, &mut LiveEntries::default(), |_| Ok(vec!["live".into()]));
        assert_eq!(
            item(json!({"payload":{"action":"remove","matched_entry":"live"}}))["unpinned"],
            false
        )
    }
    #[test]
    fn batch() {
        let item =
            |r: Value| review_item(&r, &mut LiveEntries::default(), |_| Ok(vec!["live".into()]));
        let v = item(
            json!({"payload":{"action":"batch","operations":[{"action":"remove"},{"action":"patch","matched_entry":"old"}]}}),
        );
        assert_eq!(v["unpinned"], true);
        assert_eq!(v["stale"], true)
    }
    #[test]
    fn unknown() {
        let item =
            |r: Value| review_item(&r, &mut LiveEntries::default(), |_| Ok(vec!["live".into()]));
        let v = item(json!({"payload":{"target":"else","summary":"bad"}}));
        assert_eq!(v["operations"], json!([]));
        assert_eq!(v["summary"], "bad")
    }
}

mod review {
    use super::*;
    #[test]
    fn empty() {
        let s = Store::new();
        let h = s.host();
        assert_eq!(
            get(&h, ROOT).unwrap(),
            json!({"write_approval":true,"items":[]})
        );
        cleanup(&s)
    }
    #[test]
    fn list() {
        let s = Store::new();
        let h = s.host();
        let id = s.add("hello");
        let v = get(&h, ROOT).unwrap();
        assert_eq!(v["items"][0]["id"], id);
        assert_eq!(v["items"][0]["operations"][0]["after"], "hello");
        cleanup(&s)
    }
    #[test]
    fn read_only() {
        let s = Store::new();
        let h = s.host();
        let id = s.add("x");
        let mut h = h;
        h.writable = false;
        assert!(get(&h, ROOT).is_ok());
        assert_eq!(post(&h, &id, "approve", Value::Null), Err(403));
        cleanup(&s)
    }
    #[test]
    fn method() {
        let s = Store::new();
        let h = s.host();
        assert!(put(&h, ROOT, json!({})).is_err());
        assert_eq!(Unavailable(503).load(), Err(503));
        cleanup(&s)
    }
    #[test]
    fn approve_one() {
        let s = Store::new();
        let h = s.host();
        let id = s.add("one");
        s.add("two");
        let v = approve(&h, &id);
        assert_eq!(v["applied"], 1);
        assert_eq!(v["remaining"], 1);
        assert_eq!(v["warnings"], json!([format!("{id}: notice")]));
        cleanup(&s)
    }
    #[test]
    fn approve_all() {
        let s = Store::new();
        let h = s.host();
        s.add("one");
        s.add("two");
        let v = approve(&h, "ALL");
        assert_eq!(v["applied"], 2);
        assert_eq!(v["remaining"], 0);
        cleanup(&s)
    }
    #[test]
    fn discard() {
        let s = Store::new();
        let h = s.host();
        let id = s.add("one");
        assert_eq!(
            post(&h, &id, "discard", Value::Null).unwrap(),
            json!({"ok":true,"discarded":1,"remaining":0,"failed":[]})
        );
        assert_eq!(s.commits.get(), 0);
        cleanup(&s)
    }
    #[test]
    fn late() {
        let s = Store::new();
        let h = s.host();
        let id = s.add("seen");
        s.add("later");
        let v = post(&h, "all", "approve", json!({"ids":[id,id]})).unwrap();
        assert_eq!(v["remaining"], 1);
        assert_eq!(*s.entries.borrow(), ["seen"]);
        cleanup(&s)
    }
    #[test]
    fn order() {
        let s = Store::new();
        let h = s.host();
        let a = s.add("a");
        let b = s.add("b");
        post(&h, "all", "approve", json!({"ids":[b,a]})).unwrap();
        assert_eq!(*s.entries.borrow(), ["b", "a"]);
        cleanup(&s)
    }
    #[test]
    fn selected_discard() {
        let s = Store::new();
        let h = s.host();
        let a = s.add("a");
        let b = s.add("b");
        let v = post(&h, "all", "discard", json!({"ids":[a]})).unwrap();
        assert_eq!(v["discarded"], 1);
        assert_eq!(get(&h, ROOT).unwrap()["items"][0]["id"], b);
        cleanup(&s)
    }
    #[test]
    fn no_selection() {
        let s = Store::new();
        let h = s.host();
        s.add("x");
        let v = post(&h, "all", "discard", json!({"ids":[]})).unwrap();
        assert_eq!(v["remaining"], 1);
        cleanup(&s)
    }
    #[test]
    fn named() {
        let s = Store::new();
        let h = s.host();
        let id = s.add("x");
        assert_eq!(
            post(&h, &id, "approve", json!({"ids":["bad"]})).unwrap()["applied"],
            1
        );
        cleanup(&s)
    }
    #[test]
    fn unknown() {
        let s = Store::new();
        let h = s.host();
        assert_eq!(post(&h, "abcdefff", "approve", Value::Null), Err(404));
        cleanup(&s)
    }
    #[test]
    fn bad_id() {
        let s = Store::new();
        let h = s.host();
        assert_eq!(post(&h, "bad", "discard", Value::Null), Err(400));
        cleanup(&s)
    }
    #[test]
    fn list_type() {
        let s = Store::new();
        let h = s.host();
        assert_eq!(post(&h, "all", "discard", json!({"ids":[2]})), Err(422));
        cleanup(&s)
    }
    #[test]
    fn busy() {
        let s = Store::new();
        let h = s.host();
        s.locked.set(true);
        assert_eq!(get(&h, ROOT), Err(409));
        assert_eq!(post(&h, "all", "approve", Value::Null), Err(409));
        cleanup(&s)
    }
    #[test]
    fn validation() {
        let s = Store::new();
        let h = s.host();
        s.locked.set(true);
        assert_eq!(post(&h, "all", "approve", json!({"ids":["bad"]})), Err(400));
        cleanup(&s)
    }
    #[test]
    fn profile() {
        let s = Store::new();
        let h = s.host();
        assert_eq!(get(&h, "memory/pending?profile=other"), Err(404));
        cleanup(&s)
    }
    #[test]
    fn scoped() {
        let s = Store::new();
        let h = s.host();
        assert_eq!(
            request(
                &h,
                "GET",
                "memory/pending?profile=other",
                Some("home"),
                Value::Null
            ),
            Err(403)
        );
        cleanup(&s)
    }
    #[test]
    fn multiple() {
        let s = Store::new();
        let h = s.host();
        let mut h = h;
        h.profiles.insert("other".into(), &s);
        assert_eq!(post(&h, "all", "discard", Value::Null), Err(400));
        cleanup(&s)
    }
    #[test]
    fn explicit() {
        let s = Store::new();
        let h = s.host();
        let mut h = h;
        h.profiles.insert("other".into(), &s);
        assert!(post(&h, "all", "discard?profile=home", Value::Null).is_ok());
        cleanup(&s)
    }
    #[test]
    fn offline() {
        let s = Store::new();
        let h = s.host();
        s.add("x");
        s.offline.set(true);
        let v = get(&h, ROOT).unwrap();
        assert_eq!(v["items"][0]["operations"], json!([]));
        assert_eq!(v["items"][0]["unpinned"], true);
        assert_eq!(approve(&h, "all")["remaining"], 1);
        cleanup(&s)
    }
    #[test]
    fn discard_offline() {
        let s = Store::new();
        let h = s.host();
        s.add("x");
        s.offline.set(true);
        assert_eq!(
            post(&h, "all", "discard", Value::Null).unwrap()["discarded"],
            1
        );
        cleanup(&s)
    }
    #[test]
    fn refusal() {
        let s = Store::new();
        let h = s.host();
        s.add("x");
        s.denied.set(true);
        assert_eq!(approve(&h, "all")["ok"], false);
        assert_eq!(
            post(&h, "all", "discard", Value::Null).unwrap()["remaining"],
            1
        );
        cleanup(&s)
    }
    #[test]
    fn partial() {
        let s = Store::new();
        let h = s.host();
        s.add("a");
        s.stage(json!({"target":"memory","action":"remove","matched_entry":"old"}));
        let v = approve(&h, "all");
        assert_eq!(v["applied"], 1);
        assert_eq!(v["remaining"], 1);
        assert_eq!(v["ok"], false);
        cleanup(&s)
    }
    #[test]
    fn unbound() {
        let s = Store::new();
        let h = s.host();
        let id = s.stage(json!({"action":"remove","target":"memory","old_text":"text"}));
        assert_eq!(approve(&h, &id)["remaining"], 1);
        assert_eq!(s.commits.get(), 0);
        cleanup(&s)
    }
    #[test]
    fn disabled() {
        let s = Store::new();
        let h = s.host();
        s.stage(json!({"target":"user","action":"add","content":"test"}));
        assert_eq!(approve(&h, "all")["applied"], 0);
        cleanup(&s)
    }
    #[test]
    fn conflict() {
        let s = Store::new();
        let h = s.host();
        s.add("x");
        s.blocked.set(true);
        assert_eq!(approve(&h, "all")["failed"][0]["error"], "conflict");
        s.blocked.set(false);
        assert_eq!(approve(&h, "all")["applied"], 1);
        cleanup(&s)
    }
    #[test]
    fn chain() {
        let s = Store::new();
        let h = s.host();
        let id=s.stage(json!({"target":"memory","action":"batch","operations":[{"action":"add","content":"one"},{"action":"patch","old_text":"one","content":"two","matched_entry":"one"}]}));
        assert_eq!(approve(&h, &id)["ok"], true);
        assert_eq!(*s.entries.borrow(), ["two"]);
        cleanup(&s)
    }
}
struct Retry;
impl Review for Retry {
    fn home(&self) -> &Path {
        panic!()
    }
    fn enabled(&self) -> bool {
        true
    }
    fn entries(&self, _: &str) -> Result<Vec<String>, u16> {
        panic!()
    }
    fn limit(&self, _: &str) -> Option<usize> {
        panic!()
    }
    fn authorize_record(&self, _: &Value, _: bool) -> bool {
        true
    }
    fn receipt(&self, _: &Value) -> Option<Value> {
        Some(json!({}))
    }
    fn commit(&self, _: &Value, _: &[String], _: &MemoryPlan) -> Result<Value, String> {
        panic!()
    }
    fn pending(&self) -> Result<Vec<Value>, u16> {
        Ok(vec![json!({"id":"abc12345"})])
    }
    fn discard(&self, _: &Value) -> bool {
        false
    }
}
#[test]
fn retry_cleanup_only() {
    let v = act(&Retry, Selection::All, true).unwrap();
    assert_eq!(v["warnings"].as_array().unwrap().len(), 1);
    assert_eq!(v["remaining"], 1)
}
#[test]
fn failed_discard() {
    let v = act(&Retry, Selection::All, false).unwrap();
    assert_eq!(v["ok"], false);
    assert_eq!(v["failed"][0]["id"], "abc12345")
}
