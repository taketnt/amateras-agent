use amateras_agent::hermes_cli::{
    dashboard_auth::base::{Principal, Source},
    github_pr_preview::{Budget, Previews, Reader, Reference, Reply},
    web_server_app::{App, Request},
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Barrier, Mutex,
    },
    thread,
    time::{Duration, Instant},
};
fn id(number: usize) -> Reference {
    Reference::new("Org", "App", &number.to_string()).unwrap()
}
fn seconds(n: u64) -> Duration {
    Duration::from_secs(n)
}
fn reply(code: u16) -> Reply {
    Reply {
        status: code,
        data: json!({"title":"first","body":"# Summary\nOne","base":{"repo":{"private":true}}}),
        ..Default::default()
    }
}
struct Fixture {
    start: Instant,
    elapsed: AtomicUsize,
    calls: AtomicUsize,
    responses: Mutex<VecDeque<Reply>>,
}
impl Fixture {
    fn new(responses: Vec<Reply>) -> Self {
        Self {
            start: Instant::now(),
            elapsed: AtomicUsize::new(0),
            calls: AtomicUsize::new(0),
            responses: Mutex::new(responses.into()),
        }
    }
    fn at(&self, n: usize) {
        self.elapsed.store(n, Ordering::SeqCst)
    }
    fn count(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}
impl Reader for Fixture {
    fn fetch(&self, r: &Reference) -> Reply {
        let n = self.calls.fetch_add(1, Ordering::SeqCst);
        self.responses
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| Reply {
                status: 200,
                data: json!({"title":format!("{} {n}",r.api_url())}),
                ..Default::default()
            })
    }
    fn now(&self) -> Instant {
        self.start + seconds(self.elapsed.load(Ordering::SeqCst) as u64)
    }
    fn wall(&self) -> f64 {
        1000.
    }
}
mod budgets {
    use super::*;
    fn exhaust(b: &Budget, now: Instant, count: usize) {
        for _ in 0..count {
            assert!(b.admit(now))
        }
        assert!(!b.admit(now))
    }
    #[test]
    fn anonymous() {
        let b = Budget::new(false);
        exhaust(&b, Instant::now(), 10)
    }
    #[test]
    fn authenticated() {
        let b = Budget::new(true);
        exhaust(&b, Instant::now(), 30)
    }
    #[test]
    fn anon_refill() {
        let now = Instant::now();
        let b = Budget::new(false);
        exhaust(&b, now, 10);
        assert!(!b.admit(now + seconds(119)));
        assert!(b.admit(now + seconds(120)))
    }
    #[test]
    fn auth_refill() {
        let now = Instant::now();
        let b = Budget::new(true);
        exhaust(&b, now, 30);
        assert!(!b.admit(now + seconds(5)));
        assert!(b.admit(now + seconds(6)))
    }
    #[test]
    fn capped() {
        let now = Instant::now();
        let b = Budget::new(true);
        exhaust(&b, now, 30);
        exhaust(&b, now + seconds(10000), 30)
    }
    #[test]
    fn cooldown() {
        let now = Instant::now();
        let b = Budget::new(true);
        b.cooldown(now, seconds(12));
        assert!(!b.admit(now + seconds(11)));
        assert!(b.admit(now + seconds(12)))
    }
    #[test]
    fn longer_wins() {
        let now = Instant::now();
        let b = Budget::new(true);
        b.cooldown(now, seconds(120));
        b.cooldown(now + seconds(1), seconds(60));
        assert!(!b.admit(now + seconds(61)))
    }
    #[test]
    fn extends() {
        let now = Instant::now();
        let b = Budget::new(true);
        b.cooldown(now, seconds(60));
        b.cooldown(now + seconds(30), seconds(60));
        assert!(!b.admit(now + seconds(61)));
        assert!(b.admit(now + seconds(90)))
    }
    #[test]
    fn backward_clock() {
        let now = Instant::now();
        let b = Budget::new(false);
        exhaust(&b, now + seconds(200), 10);
        assert!(!b.admit(now));
        assert!(!b.admit(now + seconds(200)))
    }
    #[test]
    fn independent() {
        let a = Budget::new(true);
        let b = Budget::new(true);
        let now = Instant::now();
        a.cooldown(now, seconds(60));
        assert!(b.admit(now))
    }
}
mod cache {
    use super::*;
    fn expiry(first: Reply, ttl: usize) {
        let f = Fixture::new(vec![first]);
        let b = Budget::new(true);
        let h = Previews::new("work", &f, &b);
        let initial = h.get(&id(1));
        f.at(ttl - 1);
        assert_eq!(h.get(&id(1)), initial);
        assert_eq!(f.count(), 1);
        f.at(ttl);
        assert!(h.get(&id(1)).is_ok());
        assert_eq!(f.count(), 2)
    }
    #[test]
    fn active() {
        expiry(reply(200), 300)
    }
    #[test]
    fn draft() {
        let mut r = reply(200);
        r.data["draft"] = true.into();
        expiry(r, 300)
    }
    #[test]
    fn merged() {
        let mut r = reply(200);
        r.data["merged"] = true.into();
        expiry(r, 1800)
    }
    #[test]
    fn closed() {
        let mut r = reply(200);
        r.data["state"] = "closed".into();
        expiry(r, 1800)
    }
    #[test]
    fn unavailable() {
        expiry(reply(503), 60)
    }
    #[test]
    fn forbidden() {
        expiry(reply(403), 60)
    }
    #[test]
    fn unauthorized() {
        expiry(reply(401), 60)
    }
    #[test]
    fn missing() {
        expiry(reply(404), 600)
    }
    #[test]
    fn malformed() {
        expiry(
            Reply {
                status: 200,
                ..Default::default()
            },
            60,
        )
    }
    #[test]
    fn statuses() {
        for (code, status) in [
            (401, 404),
            (403, 404),
            (404, 404),
            (429, 429),
            (0, 502),
            (500, 502),
            (302, 502),
        ] {
            let f = Fixture::new(vec![reply(code)]);
            let b = Budget::new(false);
            assert_eq!(Previews::new("work", &f, &b).get(&id(1)), Err(status))
        }
    }
    #[test]
    fn case_insensitive() {
        let f = Fixture::new(vec![]);
        let b = Budget::new(false);
        let h = Previews::new("work", &f, &b);
        assert_eq!(
            h.get(&id(1)),
            h.get(&Reference::new("ORG", "app", "1").unwrap())
        );
        assert_eq!(f.count(), 1)
    }
    #[test]
    fn separate_keys() {
        let f = Fixture::new(vec![]);
        let b = Budget::new(true);
        let h = Previews::new("work", &f, &b);
        for r in [
            id(1),
            id(2),
            Reference::new("owner", "App", "1").unwrap(),
            Reference::new("Org", "repo", "1").unwrap(),
        ] {
            h.get(&r).unwrap();
        }
        assert_eq!(f.count(), 4)
    }
    #[test]
    fn value_copy() {
        let f = Fixture::new(vec![reply(200)]);
        let b = Budget::new(true);
        let h = Previews::new("work", &f, &b);
        let mut r = h.get(&id(1)).unwrap();
        r["title"] = "changed".into();
        assert_eq!(h.get(&id(1)).unwrap()["title"], "first")
    }
    #[test]
    fn separate_profiles() {
        let f = Fixture::new(vec![reply(200), reply(404)]);
        let b = Budget::new(false);
        let first = Previews::new("one", &f, &b);
        let other = Previews::new("two", &f, &b);
        assert!(first.get(&id(1)).is_ok());
        assert_eq!(other.get(&id(1)), Err(404));
        assert_eq!(f.count(), 2)
    }
    #[test]
    fn rotated_grant() {
        let f = Fixture::new(vec![reply(200), reply(404)]);
        let b = Budget::new(true);
        assert!(Previews::new("same", &f, &b).get(&id(1)).is_ok());
        assert_eq!(Previews::new("same", &f, &b).get(&id(1)), Err(404))
    }
    #[test]
    fn no_charge_for_hits() {
        let f = Fixture::new(vec![]);
        let b = Budget::new(false);
        let h = Previews::new("work", &f, &b);
        for _ in 0..50 {
            h.get(&id(1)).unwrap();
        }
        for i in 2..=10 {
            h.get(&id(i)).unwrap();
        }
        assert_eq!(h.get(&id(11)), Err(429));
        assert_eq!(f.count(), 10)
    }
    #[test]
    fn response_limit() {
        let f = Fixture::new(vec![reply(429)]);
        let b = Budget::new(false);
        let h = Previews::new("work", &f, &b);
        assert_eq!(h.get(&id(1)), Err(429));
        f.at(59);
        assert_eq!(h.get(&id(2)), Err(429));
        assert_eq!(f.count(), 1);
        f.at(60);
        assert!(h.get(&id(1)).is_ok());
        assert_eq!(f.count(), 2)
    }
    #[test]
    fn expired_fallback() {
        let f = Fixture::new(vec![reply(200), reply(429)]);
        let b = Budget::new(true);
        let h = Previews::new("work", &f, &b);
        let cached = h.get(&id(1)).unwrap();
        f.at(300);
        assert_eq!(h.get(&id(1)).unwrap(), cached);
        f.at(359);
        assert_eq!(h.get(&id(1)).unwrap(), cached);
        assert_eq!(f.count(), 2);
        f.at(360);
        assert_ne!(h.get(&id(1)).unwrap(), cached)
    }
    #[test]
    fn no_stale_on_denial() {
        let f = Fixture::new(vec![reply(200), reply(403)]);
        let b = Budget::new(true);
        let h = Previews::new("work", &f, &b);
        h.get(&id(1)).unwrap();
        f.at(300);
        assert_eq!(h.get(&id(1)), Err(404))
    }
    #[test]
    fn no_stale_on_server_error() {
        let f = Fixture::new(vec![reply(200), reply(500)]);
        let b = Budget::new(true);
        let h = Previews::new("work", &f, &b);
        h.get(&id(1)).unwrap();
        f.at(300);
        assert_eq!(h.get(&id(1)), Err(502))
    }
    #[test]
    fn on_reserve() {
        let mut first = reply(200);
        first.headers = BTreeMap::from([
            ("x-ratelimit-remaining".into(), "1".into()),
            ("x-ratelimit-limit".into(), "100".into()),
            ("x-ratelimit-reset".into(), "1200".into()),
        ]);
        let f = Fixture::new(vec![first]);
        let b = Budget::new(true);
        let h = Previews::new("work", &f, &b);
        h.get(&id(1)).unwrap();
        assert_eq!(h.get(&id(2)), Err(429));
        assert!(h.get(&id(1)).is_ok());
        f.at(200);
        assert!(h.get(&id(2)).is_ok())
    }
    #[test]
    fn lru() {
        let f = Fixture::new(
            (0..257)
                .map(|_| {
                    let mut r = reply(200);
                    r.data["merged"] = true.into();
                    r
                })
                .collect(),
        );
        let b = Budget::new(true);
        let h = Previews::new("work", &f, &b);
        for i in 1..=256 {
            f.at(i * 6);
            h.get(&id(i)).unwrap();
        }
        h.get(&id(1)).unwrap();
        h.get(&id(257)).unwrap();
        h.get(&id(1)).unwrap();
        assert_eq!(f.count(), 257);
        h.get(&id(2)).unwrap();
        assert_eq!(f.count(), 258)
    }
}
mod concurrency {
    use super::*;
    struct Slow {
        total: AtomicUsize,
        active: AtomicUsize,
        peak: AtomicUsize,
        code: u16,
    }
    impl Slow {
        fn new(code: u16) -> Self {
            Self {
                total: 0.into(),
                active: 0.into(),
                peak: 0.into(),
                code,
            }
        }
    }
    impl Reader for Slow {
        fn fetch(&self, _: &Reference) -> Reply {
            self.total.fetch_add(1, Ordering::SeqCst);
            let n = self.active.fetch_add(1, Ordering::SeqCst) + 1;
            self.peak.fetch_max(n, Ordering::SeqCst);
            thread::sleep(Duration::from_millis(15));
            self.active.fetch_sub(1, Ordering::SeqCst);
            reply(self.code)
        }
    }
    fn group(s: &Slow, same: bool) {
        let b = Budget::new(true);
        let h = Previews::new("work", s, &b);
        let start = Barrier::new(12);
        thread::scope(|scope| {
            for i in 1..=12 {
                let h = &h;
                let barrier = &start;
                scope.spawn(move || {
                    barrier.wait();
                    let result = h.get(&id(if same { 1 } else { i }));
                    if s.code == 200 {
                        assert!(result.is_ok())
                    } else {
                        assert_eq!(result, Err(502))
                    }
                });
            }
        });
    }
    #[test]
    fn same_request() {
        let s = Slow::new(200);
        group(&s, true);
        assert_eq!(s.total.load(Ordering::SeqCst), 1)
    }
    #[test]
    fn failed_request() {
        let s = Slow::new(500);
        group(&s, true);
        assert_eq!(s.total.load(Ordering::SeqCst), 1)
    }
    #[test]
    fn concurrency_limit() {
        let s = Slow::new(200);
        group(&s, false);
        assert_eq!(s.total.load(Ordering::SeqCst), 12);
        assert!(s.peak.load(Ordering::SeqCst) <= 4)
    }
}
mod routes {
    use super::*;
    const QUERY: &str = "owner=Org&repo=App&number=2";
    fn user() -> Principal {
        Principal {
            source: Source::Session,
            profile: Some("work".into()),
            user: "alice".into(),
            provider: "local".into(),
            local_owner: false,
        }
    }
    fn request(h: &Previews<'_>, query: &str, who: Option<&Principal>) -> Result<Value, u16> {
        let origin = "https://app.example";
        let target = format!("/api/git/github-pr?{query}");
        let req = Request {
            method: "GET",
            target: &target,
            host: "app.example",
            origin: Some(origin),
            length: None,
            content_type: None,
            principal: who,
        };
        App::new(origin, "", 16384, "webapp")
            .unwrap()
            .dispatch(req, &[][..], h)
    }
    fn reject(query: &str, who: Option<&Principal>, code: u16) {
        let f = Fixture::new(vec![]);
        let b = Budget::new(true);
        let h = Previews::new("work", &f, &b);
        assert_eq!(request(&h, query, who), Err(code));
        assert_eq!(f.count(), 0)
    }
    #[test]
    fn accepted() {
        let f = Fixture::new(vec![reply(200)]);
        let b = Budget::new(true);
        let h = Previews::new("work", &f, &b);
        let r = request(&h, QUERY, Some(&user())).unwrap();
        assert_eq!(r["number"], 2);
        assert_eq!(r["isPrivate"], true);
        assert_eq!(r["bodyExcerpt"], "One");
        assert_eq!(f.count(), 1)
    }
    #[test]
    fn explicit() {
        let f = Fixture::new(vec![reply(200)]);
        let b = Budget::new(true);
        let h = Previews::new("work", &f, &b);
        assert!(request(&h, &format!("{QUERY}&profile=work"), Some(&user())).is_ok())
    }
    #[test]
    fn missing() {
        reject("owner=Org&repo=App", Some(&user()), 400)
    }
    #[test]
    fn bad_number() {
        reject("owner=Org&repo=App&number=01", Some(&user()), 400)
    }
    #[test]
    fn path() {
        reject("owner=Org&repo=a%2Fb&number=2", Some(&user()), 400)
    }
    #[test]
    fn anonymous() {
        reject(QUERY, None, 401)
    }
    #[test]
    fn other_profile() {
        reject(&format!("{QUERY}&profile=other"), Some(&user()), 403)
    }
    #[test]
    fn other_grant() {
        let mut p = user();
        p.profile = Some("other".into());
        reject(QUERY, Some(&p), 403)
    }
    #[test]
    fn upstream_codes() {
        for (status, expected) in [(404, 404), (403, 404), (429, 429), (503, 502)] {
            let f = Fixture::new(vec![reply(status)]);
            let b = Budget::new(true);
            let h = Previews::new("work", &f, &b);
            assert_eq!(request(&h, QUERY, Some(&user())), Err(expected))
        }
    }
}
