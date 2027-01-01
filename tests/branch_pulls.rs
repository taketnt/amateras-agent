use amateras_agent::hermes_cli::web_git::{Login, LoginCache, PullQuery, PullReader, Repository};
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Mutex,
    },
    time::{Duration, Instant},
};
struct Source {
    start: Instant,
    tick: AtomicUsize,
    logged: AtomicBool,
    available: bool,
    probes: AtomicUsize,
    current: Option<Value>,
    views: AtomicUsize,
    replies: Mutex<VecDeque<Option<Value>>>,
    queries: Mutex<Vec<String>>,
}
impl Source {
    fn new(replies: Vec<Option<Value>>) -> Self {
        Self {
            start: Instant::now(),
            tick: 0.into(),
            logged: true.into(),
            available: true,
            probes: 0.into(),
            current: None,
            views: 0.into(),
            replies: Mutex::new(replies.into()),
            queries: Mutex::new(vec![]),
        }
    }
    fn at(&self, n: usize) {
        self.tick.store(n, Ordering::SeqCst)
    }
    fn probes(&self) -> usize {
        self.probes.load(Ordering::SeqCst)
    }
    fn logout(&self) {
        self.logged.store(false, Ordering::SeqCst)
    }
    fn queries(&self) -> Vec<String> {
        self.queries.lock().unwrap().clone()
    }
}
impl PullReader for Source {
    fn auth(&self) -> Login {
        self.probes.fetch_add(1, Ordering::SeqCst);
        Login {
            available: self.available,
            authenticated: self.logged.load(Ordering::SeqCst),
        }
    }
    fn current(&self) -> Option<Value> {
        self.views.fetch_add(1, Ordering::SeqCst);
        self.current.clone()
    }
    fn query(&self, q: &PullQuery) -> Option<Value> {
        self.queries.lock().unwrap().push(q.as_str().into());
        self.replies.lock().unwrap().pop_front().flatten()
    }
    fn clock(&self) -> Instant {
        self.start + Duration::from_secs(self.tick.load(Ordering::SeqCst) as u64)
    }
}
fn repo() -> Repository {
    Repository::new("acme", "app").unwrap()
}
fn node(branch: &str, n: u64) -> Value {
    json!({"title":"Add docs","isCrossRepository":false,"isDraft":true,"number":n,"state":"OPEN",
        "headRefName":branch,"url":format!("https://github.com/acme/app/pull/{n}")})
}
fn reply(payload: Value) -> Option<Value> {
    Some(json!({"data":{"repository":payload}}))
}
fn rows(branch: &str, candidates: Vec<Value>) -> Value {
    let s = Source::new(vec![reply(json!({"b0":{"nodes":candidates}}))]);
    repo().pulls(&s, &[branch.into()], &[])["prs"].take()
}
fn named(n: usize) -> Vec<String> {
    (0..n).map(|i| format!("topic/{i}")).collect()
}
mod login {
    use super::*;
    #[test]
    fn initial() {
        let s = Source::new(vec![]);
        let cache = LoginCache::default();
        let v = cache.get(&s, false);
        assert!(v.available && v.authenticated);
        assert_eq!(s.probes(), 1)
    }
    #[test]
    fn unavailable() {
        let mut s = Source::new(vec![]);
        s.available = false;
        let l = LoginCache::default().get(&s, false);
        assert!(!l.authenticated && !l.available)
    }
    #[test]
    fn anonymous() {
        let s = Source::new(vec![]);
        s.logout();
        let l = LoginCache::default().get(&s, false);
        assert!(l.available && !l.authenticated)
    }
    #[test]
    fn ttl() {
        let s = Source::new(vec![]);
        let c = LoginCache::default();
        c.get(&s, false);
        s.logout();
        s.at(299);
        assert!(c.get(&s, false).authenticated);
        assert_eq!(s.probes(), 1);
        s.at(300);
        assert!(!c.get(&s, false).authenticated);
        assert_eq!(s.probes(), 2)
    }
    #[test]
    fn refresh() {
        let s = Source::new(vec![]);
        let c = LoginCache::default();
        c.get(&s, false);
        s.logout();
        assert!(!c.get(&s, true).authenticated);
        assert_eq!(s.probes(), 2);
        assert!(!c.get(&s, false).authenticated);
        assert_eq!(s.probes(), 2)
    }
    #[test]
    fn refreshed_ttl() {
        let s = Source::new(vec![]);
        let c = LoginCache::default();
        c.get(&s, false);
        s.at(120);
        c.get(&s, true);
        s.at(300);
        c.get(&s, false);
        assert_eq!(s.probes(), 2);
        s.at(420);
        c.get(&s, false);
        assert_eq!(s.probes(), 3)
    }
    #[test]
    fn independent() {
        let s = Source::new(vec![]);
        let a = LoginCache::default();
        let b = LoginCache::default();
        a.get(&s, false);
        s.logout();
        assert!(!b.get(&s, false).authenticated);
        assert!(a.get(&s, false).authenticated)
    }
    #[test]
    fn concurrent() {
        let s = Source::new(vec![]);
        let cache = LoginCache::default();
        let barrier = std::sync::Barrier::new(8);
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    barrier.wait();
                    assert!(cache.get(&s, false).authenticated)
                });
            }
        });
        assert_eq!(s.probes(), 1)
    }
}
mod ship {
    use super::*;
    fn view(pr: Value) -> Value {
        let mut s = Source::new(vec![]);
        s.current = Some(pr);
        repo().ship_info(&s)
    }
    #[test]
    fn active() {
        assert_eq!(
            view(node("dev", 7)),
            json!({"ghReady":true,"pr":{"url":"https://github.com/acme/app/pull/7","state":"OPEN","number":7}})
        )
    }
    #[test]
    fn none() {
        let s = Source::new(vec![]);
        assert_eq!(repo().ship_info(&s), json!({"ghReady":true,"pr":null}))
    }
    #[test]
    fn not_logged() {
        let s = Source::new(vec![]);
        s.logout();
        assert_eq!(repo().ship_info(&s), json!({"ghReady":false,"pr":null}));
        assert_eq!(s.views.load(Ordering::SeqCst), 0)
    }
    #[test]
    fn no_cli() {
        let mut s = Source::new(vec![]);
        s.available = false;
        assert_eq!(repo().ship_info(&s)["ghReady"], false);
        assert_eq!(s.views.load(Ordering::SeqCst), 0)
    }
    #[test]
    fn no_url() {
        assert!(view(json!({"number":1}))["pr"].is_null())
    }
    #[test]
    fn unrelated_url() {
        let mut pr = node("dev", 1);
        pr["url"] = "https://github.com/acme/other/pull/1".into();
        assert!(view(pr)["pr"].is_null())
    }
    #[test]
    fn mismatch() {
        let mut pr = node("dev", 1);
        pr["number"] = 2.into();
        assert!(view(pr)["pr"].is_null())
    }
    #[test]
    fn url_case() {
        let mut pr = node("dev", 1);
        pr["url"] = "https://github.com/ACME/App/pull/1/".into();
        assert_eq!(view(pr)["pr"]["number"], 1)
    }
    #[test]
    fn external() {
        let mut pr = node("dev", 1);
        pr["url"] = "https://example.invalid/acme/app/pull/1".into();
        assert!(view(pr)["pr"].is_null())
    }
    #[test]
    fn closed() {
        let mut pr = node("dev", 1);
        pr["state"] = "CLOSED".into();
        assert_eq!(view(pr)["pr"]["state"], "CLOSED")
    }
    #[test]
    fn invalid_numbers() {
        for n in [0, 2147483648, u64::MAX] {
            assert!(view(node("dev", n))["pr"].is_null())
        }
    }
    #[test]
    fn invalid_repo() {
        for (a, b) in [
            ("", "repo"),
            ("org", "."),
            ("a--b", "app"),
            ("org", "x/y"),
            ("-name", "repo"),
            ("org", "app\""),
        ] {
            assert!(matches!(Repository::new(a, b), Err(400)))
        }
    }
}
mod queries {
    use super::*;
    #[test]
    fn empty() {
        let s = Source::new(vec![]);
        assert_eq!(
            repo().pulls(&s, &[], &[]),
            json!({"ghReady":false,"prs":[]})
        );
        assert_eq!(s.probes(), 0)
    }
    #[test]
    fn empty_values() {
        let s = Source::new(vec![]);
        repo().pulls(
            &s,
            &["".into(), "line\nbreak".into(), "x".repeat(1025)],
            &[0, u64::MAX],
        );
        assert_eq!(s.probes(), 0)
    }
    #[test]
    fn unauthenticated() {
        let s = Source::new(vec![]);
        s.logout();
        assert_eq!(
            repo().pulls(&s, &named(2), &[1]),
            json!({"ghReady":false,"prs":[]})
        );
        assert!(s.queries().is_empty())
    }
    #[test]
    fn missing_cli() {
        let mut s = Source::new(vec![]);
        s.available = false;
        assert_eq!(repo().pulls(&s, &named(1), &[])["ghReady"], false);
        assert!(s.queries().is_empty())
    }
    #[test]
    fn fields() {
        let s = Source::new(vec![]);
        repo().pulls(&s, &named(1), &[]);
        let q = &s.queries()[0];
        for field in [
            "query { repository(owner: \"acme\", name: \"app\")",
            "b0: pullRequests(headRefName: \"topic/0\", first: 5",
            "orderBy: {field: CREATED_AT, direction: DESC}",
            "number state isDraft isCrossRepository title url headRefName",
        ] {
            assert!(q.contains(field), "{q}")
        }
    }
    #[test]
    fn escape() {
        let s = Source::new(vec![]);
        let name = "ref\"\\name) { extra }";
        repo().pulls(&s, &[name.into()], &[]);
        let q = &s.queries()[0];
        assert!(q.contains(&format!("headRefName: {}", json!(name))));
        assert_eq!(q.matches("pullRequests(").count(), 1)
    }
    #[test]
    fn repeated_names() {
        let s = Source::new(vec![]);
        repo().pulls(&s, &["z".into(), "z".into(), "a".into(), "z".into()], &[]);
        let q = &s.queries()[0];
        assert_eq!(q.matches("pullRequests(").count(), 2);
        assert!(q.contains("b0: pullRequests(headRefName: \"z\""));
        assert!(q.contains("b1: pullRequests(headRefName: \"a\""))
    }
    #[test]
    fn repeated_numbers() {
        let s = Source::new(vec![]);
        repo().pulls(&s, &[], &[0, 55, 55, 2, 2]);
        let q = &s.queries()[0];
        assert_eq!(q.matches("pullRequest(").count(), 2);
        assert!(q.contains("n0: pullRequest(number: 55)"));
        assert!(q.contains("n1: pullRequest(number: 2)"))
    }
    #[test]
    fn separate_namespaces() {
        let s = Source::new(vec![]);
        repo().pulls(&s, &named(1), &[5]);
        let q = s.queries();
        assert_eq!(q.len(), 2);
        assert!(q[0].contains("b0:"));
        assert!(!q[0].contains("n0:"));
        assert!(q[1].contains("n0:"));
        assert!(!q[1].contains("b0:"))
    }
    #[test]
    fn exact_chunk() {
        let s = Source::new(vec![]);
        repo().pulls(&s, &named(50), &[]);
        assert_eq!(s.queries().len(), 1);
        assert!(s.queries()[0].contains("b49:"))
    }
    #[test]
    fn next_chunk() {
        let s = Source::new(vec![]);
        repo().pulls(&s, &named(51), &[]);
        let q = s.queries();
        assert_eq!(q.len(), 2);
        assert!(q[1].contains("b0: pullRequests(headRefName: \"topic/50\""));
        assert_eq!(q[1].matches("pullRequests(").count(), 1)
    }
    #[test]
    fn number_chunks() {
        let s = Source::new(vec![]);
        repo().pulls(&s, &[], &(1..=101).collect::<Vec<_>>());
        let q = s.queries();
        assert_eq!(q.len(), 3);
        assert!(q[2].contains("n0: pullRequest(number: 101)"))
    }
    #[test]
    fn caps() {
        let s = Source::new(vec![]);
        repo().pulls(&s, &named(301), &(1..=301).collect::<Vec<_>>());
        let q = s.queries();
        assert_eq!(q.len(), 12);
        assert!(q[5].contains("topic/299"));
        assert!(!q[5].contains("topic/300"));
        assert!(q[11].contains("number: 300)"));
        assert!(!q[11].contains("number: 301)"))
    }
    #[test]
    fn duplicates_before_cap() {
        let s = Source::new(vec![]);
        let mut branches = vec!["same".into(); 301];
        branches.push("last".into());
        repo().pulls(&s, &branches, &[]);
        assert!(s.queries()[0].contains("last"))
    }
    #[test]
    fn max_number() {
        let s = Source::new(vec![]);
        repo().pulls(&s, &[], &[2147483647, 2147483648]);
        assert!(s.queries()[0].contains("number: 2147483647)"));
        assert_eq!(s.queries()[0].matches("pullRequest(").count(), 1)
    }
}
mod results {
    use super::*;
    #[test]
    fn payload() {
        assert_eq!(
            rows("dev", vec![node("dev", 42)]),
            json!([{"branch":"dev","number":42,"title":"Add docs","url":"https://github.com/acme/app/pull/42","state":"open","draft":true}])
        )
    }
    #[test]
    fn latest() {
        assert_eq!(
            rows("main", vec![node("main", 4), node("main", 2)])[0]["number"],
            4
        )
    }
    #[test]
    fn fork_only() {
        let mut pr = node("main", 3);
        pr["isCrossRepository"] = true.into();
        assert_eq!(rows("main", vec![pr]), json!([]))
    }
    #[test]
    fn fork_then_own() {
        let mut pr = node("main", 3);
        pr["isCrossRepository"] = true.into();
        assert_eq!(rows("main", vec![pr, node("main", 1)])[0]["number"], 1)
    }
    #[test]
    fn ambiguous_origin() {
        let mut pr = node("main", 3);
        pr["isCrossRepository"] = Value::Null;
        assert_eq!(rows("main", vec![pr]), json!([]))
    }
    #[test]
    fn wrong_branch() {
        assert_eq!(rows("dev", vec![node("main", 3)]), json!([]))
    }
    #[test]
    fn wrong_case() {
        assert_eq!(rows("Dev", vec![node("dev", 3)]), json!([]))
    }
    #[test]
    fn missing_node() {
        assert_eq!(
            rows("dev", vec![Value::Null, node("dev", 2)])[0]["number"],
            2
        )
    }
    #[test]
    fn reply_limit() {
        let mut values = vec![Value::Null; 5];
        values.push(node("dev", 1));
        assert_eq!(rows("dev", values), json!([]))
    }
    #[test]
    fn numeric_fork() {
        let mut pr = node("main", 3);
        pr["isCrossRepository"] = true.into();
        let s = Source::new(vec![reply(json!({"n0":pr}))]);
        assert_eq!(repo().pulls(&s, &[], &[3])["prs"][0]["number"], 3)
    }
    #[test]
    fn numeric_mismatch() {
        let s = Source::new(vec![reply(json!({"n0":node("main",3)}))]);
        assert_eq!(repo().pulls(&s, &[], &[4])["prs"], json!([]))
    }
    #[test]
    fn no_branch() {
        let s = Source::new(vec![reply(json!({"n0":node("",3)}))]);
        assert_eq!(repo().pulls(&s, &[], &[3])["prs"], json!([]))
    }
    #[test]
    fn unsolicited() {
        let s = Source::new(vec![reply(
            json!({"n1":node("main",3),"b0":{"nodes":[node("dev",2)]}}),
        )]);
        assert_eq!(repo().pulls(&s, &[], &[3])["prs"], json!([]))
    }
    #[test]
    fn order() {
        let s = Source::new(vec![
            reply(json!({"b1":{"nodes":[node("a",1)]},"b0":{"nodes":[node("z",2)]}})),
            reply(json!({"n0":node("other",3)})),
        ]);
        let p = repo().pulls(&s, &["z".into(), "a".into()], &[3]);
        assert_eq!(p["prs"][0]["branch"], "z");
        assert_eq!(p["prs"][1]["branch"], "a");
        assert_eq!(p["prs"][2]["branch"], "other")
    }
    #[test]
    fn failed_chunk() {
        let s = Source::new(vec![
            None,
            reply(json!({"b0":{"nodes":[node("topic/50",4)]}})),
        ]);
        let v = repo().pulls(&s, &named(51), &[]);
        assert_eq!(v["ghReady"], true);
        assert_eq!(v["prs"][0]["number"], 4)
    }
    #[test]
    fn malformed_chunk() {
        let s = Source::new(vec![
            Some(json!({"errors":["failure"]})),
            reply(json!({"n0":node("main",1)})),
        ]);
        assert_eq!(repo().pulls(&s, &named(1), &[1])["prs"][0]["number"], 1)
    }
    #[test]
    fn null_repository() {
        let s = Source::new(vec![reply(Value::Null)]);
        assert_eq!(
            repo().pulls(&s, &named(1), &[]),
            json!({"ghReady":true,"prs":[]})
        )
    }
    #[test]
    fn omitted_optional_values() {
        let mut pr = node("dev", 1);
        pr["state"] = Value::Null;
        pr["title"] = Value::Null;
        pr["isDraft"] = Value::Null;
        let result = rows("dev", vec![pr]);
        assert_eq!(result[0]["draft"], false);
        assert_eq!(result[0]["title"], "");
        assert_eq!(result[0]["state"], "")
    }
}
