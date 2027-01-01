use amateras_agent::hermes_cli::{
    dashboard_auth::base::{Principal, Source},
    github_pr_preview::{Budget, Previews, Reader, Reference, Reply},
    web_deps::Host,
    web_git::{Inventory, Login, PullQuery, PullReader, Repository, Review},
    web_routers::git::{GitDashboard, GitReview, GitWorkspace, GithubDashboard},
    web_server_app::{App, Request},
};
use serde_json::{json, Value};
use std::{
    path::Path,
    sync::atomic::{AtomicUsize, Ordering},
};
const HOME: &str = "/home/dev";
const ROOT: &str = "/home/dev/app";
const LIST: &str = "review/pr-list";
const SHIP: &str = "review/ship-info?path=~/app";
const AUTH: &str = "gh-auth";
const PREVIEW: &str = "github-pr?owner=team&repo=app&number=1";
struct Mock {
    repo: Repository,
    probes: AtomicUsize,
    queries: AtomicUsize,
    views: AtomicUsize,
    previews: AtomicUsize,
    available: bool,
    authenticated: bool,
}
fn node() -> Value {
    json!({"number":1,"state":"MERGED","headRefName":"doc","url":"https://github.com/team/app/pull/1","isCrossRepository":false,"title":"Notes"})
}
impl Mock {
    fn new() -> Self {
        Self {
            repo: Repository::new("team", "app").unwrap(),
            probes: 0.into(),
            queries: 0.into(),
            views: 0.into(),
            previews: 0.into(),
            available: true,
            authenticated: true,
        }
    }
    fn host(&self) -> GithubDashboard<'_> {
        GithubDashboard::new("dev", Path::new(HOME), Path::new(ROOT), &self.repo, self).unwrap()
    }
    fn idle(&self) {
        assert_eq!(self.probes.load(Ordering::SeqCst), 0);
        assert_eq!(self.queries.load(Ordering::SeqCst), 0);
        assert_eq!(self.views.load(Ordering::SeqCst), 0);
        assert_eq!(self.previews.load(Ordering::SeqCst), 0)
    }
}
impl PullReader for Mock {
    fn auth(&self) -> Login {
        self.probes.fetch_add(1, Ordering::SeqCst);
        Login {
            available: self.available,
            authenticated: self.authenticated,
        }
    }
    fn current(&self) -> Option<Value> {
        self.views.fetch_add(1, Ordering::SeqCst);
        Some(node())
    }
    fn query(&self, _: &PullQuery) -> Option<Value> {
        self.queries.fetch_add(1, Ordering::SeqCst);
        Some(json!({"data":{"repository":{"b0":{"nodes":[node()]},"n0":node()}}}))
    }
}
impl Reader for Mock {
    fn fetch(&self, _: &Reference) -> Reply {
        self.previews.fetch_add(1, Ordering::SeqCst);
        Reply {
            status: 200,
            data: json!({"title":"Preview"}),
            ..Default::default()
        }
    }
}
fn user() -> Principal {
    Principal {
        profile: Some("dev".into()),
        source: Source::Session,
        provider: "local".into(),
        local_owner: false,
        user: "alice".into(),
    }
}
fn call(
    host: &dyn Host,
    route: &str,
    p: Option<&Principal>,
    body: Option<Value>,
) -> Result<Value, u16> {
    let target = format!("/api/git/{route}");
    let origin = "https://app.example";
    let request = Request {
        method: if body.is_some() { "POST" } else { "GET" },
        target: &target,
        host: "app.example",
        origin: Some(origin),
        length: None,
        content_type: body.as_ref().map(|_| "application/json"),
        principal: p,
    };
    let bytes = body.map(|v| v.to_string()).unwrap_or_default();
    App::new(origin, "", 1 << 20, "webapp")
        .unwrap()
        .dispatch(request, bytes.as_bytes(), host)
}
fn get(h: &dyn Host, path: &str) -> Value {
    call(h, path, Some(&user()), None).unwrap()
}
fn post(h: &dyn Host, body: Value) -> Result<Value, u16> {
    call(h, LIST, Some(&user()), Some(body))
}
fn body() -> Value {
    json!({"path":"~/app","branches":["doc"]})
}
mod routes {
    use super::*;
    #[test]
    fn login() {
        let m = Mock::new();
        assert_eq!(
            get(&m.host(), AUTH),
            json!({"available":true,"authenticated":true})
        )
    }
    #[test]
    fn logged_out() {
        let mut m = Mock::new();
        m.authenticated = false;
        assert_eq!(
            get(&m.host(), AUTH),
            json!({"available":true,"authenticated":false})
        )
    }
    #[test]
    fn no_executable() {
        let mut m = Mock::new();
        m.available = false;
        assert_eq!(
            get(&m.host(), AUTH),
            json!({"available":false,"authenticated":false})
        )
    }
    #[test]
    fn cached() {
        let m = Mock::new();
        let h = m.host();
        get(&h, AUTH);
        get(&h, "gh-auth?refresh=0");
        assert_eq!(m.probes.load(Ordering::SeqCst), 1)
    }
    #[test]
    fn refresh() {
        let m = Mock::new();
        let h = m.host();
        get(&h, AUTH);
        get(&h, "gh-auth?refresh=1");
        get(&h, AUTH);
        assert_eq!(m.probes.load(Ordering::SeqCst), 2)
    }
    #[test]
    fn bad_refresh() {
        let m = Mock::new();
        assert_eq!(
            call(&m.host(), "gh-auth?refresh=maybe", Some(&user()), None),
            Err(422)
        );
        m.idle()
    }
    #[test]
    fn ship() {
        let m = Mock::new();
        assert_eq!(
            get(&m.host(), SHIP),
            json!({"ghReady":true,"pr":{"number":1,"url":"https://github.com/team/app/pull/1","state":"MERGED"}})
        );
        assert_eq!(m.views.load(Ordering::SeqCst), 1);
        assert_eq!(m.queries.load(Ordering::SeqCst), 0)
    }
    #[test]
    fn ship_absent() {
        let mut m = Mock::new();
        m.available = false;
        assert_eq!(get(&m.host(), SHIP), json!({"ghReady":false,"pr":null}));
        assert_eq!(m.views.load(Ordering::SeqCst), 0)
    }
    #[test]
    fn missing_ship_path() {
        let m = Mock::new();
        assert_eq!(
            call(&m.host(), "review/ship-info", Some(&user()), None),
            Err(422)
        );
        m.idle()
    }
    #[test]
    fn absolute_ship() {
        let m = Mock::new();
        assert_eq!(
            get(&m.host(), "review/ship-info?path=/home/dev/app")["pr"]["number"],
            1
        )
    }
    #[test]
    fn list() {
        let m = Mock::new();
        let r = post(&m.host(), body()).unwrap();
        assert_eq!(
            r,
            json!({"ghReady":true,"prs":[{"branch":"doc","number":1,"url":"https://github.com/team/app/pull/1","title":"Notes","state":"merged","draft":false}]})
        );
        assert_eq!(m.queries.load(Ordering::SeqCst), 1)
    }
    #[test]
    fn by_number() {
        let m = Mock::new();
        let r = post(&m.host(), json!({"path":ROOT,"numbers":[1]})).unwrap();
        assert_eq!(r["prs"][0]["branch"], "doc")
    }
    #[test]
    fn both() {
        let m = Mock::new();
        let r = post(
            &m.host(),
            json!({"path":ROOT,"branches":["doc","doc"],"numbers":[1,1]}),
        )
        .unwrap();
        assert_eq!(r["prs"].as_array().unwrap().len(), 2);
        assert_eq!(m.queries.load(Ordering::SeqCst), 2)
    }
    #[test]
    fn no_inputs() {
        let m = Mock::new();
        assert_eq!(
            post(&m.host(), json!({"path":ROOT})).unwrap(),
            json!({"ghReady":false,"prs":[]})
        );
        m.idle()
    }
    #[test]
    fn discarded_numbers() {
        let m = Mock::new();
        let r = post(
            &m.host(),
            json!({"path":ROOT,"numbers":[-3,0,2147483648i64]}),
        )
        .unwrap();
        assert_eq!(r["prs"], json!([]));
        m.idle()
    }
    #[test]
    fn wrong_branch() {
        let m = Mock::new();
        assert_eq!(
            post(&m.host(), json!({"path":ROOT,"branches":["other"]})).unwrap()["prs"],
            json!([])
        )
    }
    #[test]
    fn missing_path() {
        let m = Mock::new();
        assert_eq!(post(&m.host(), json!({"branches":["doc"]})), Err(422));
        m.idle()
    }
    #[test]
    fn wrong_path_type() {
        let m = Mock::new();
        assert_eq!(post(&m.host(), json!({"path":1})), Err(422));
        m.idle()
    }
    #[test]
    fn invalid_numbers() {
        let m = Mock::new();
        let h = m.host();
        for field in [
            json!(null),
            json!(1),
            json!(["1"]),
            json!([false]),
            json!([1.5]),
            json!({}),
        ] {
            assert_eq!(post(&h, json!({"path":ROOT,"numbers":field})), Err(422))
        }
        m.idle()
    }
    #[test]
    fn invalid_branches() {
        let m = Mock::new();
        let h = m.host();
        for field in [
            json!(null),
            json!("doc"),
            json!([1]),
            json!([false]),
            json!({}),
        ] {
            assert_eq!(post(&h, json!({"path":ROOT,"branches":field})), Err(422))
        }
        m.idle()
    }
}
mod boundary {
    use super::*;
    fn denied(who: Option<&Principal>) {
        let m = Mock::new();
        let h = m.host();
        assert!(call(&h, AUTH, who, None).is_err());
        assert!(call(&h, SHIP, who, None).is_err());
        assert!(call(&h, LIST, who, Some(body())).is_err());
        m.idle()
    }
    #[test]
    fn anonymous() {
        denied(None)
    }
    #[test]
    fn other_profile() {
        let mut p = user();
        p.profile = Some("other".into());
        denied(Some(&p))
    }
    #[test]
    fn invalid_user() {
        let mut p = user();
        p.user.clear();
        denied(Some(&p))
    }
    #[test]
    fn restricted_sources() {
        let mut p = user();
        for source in [
            Source::Peer,
            Source::Webhook,
            Source::SocketTicket,
            Source::Activation,
            Source::RoomGrant,
        ] {
            p.source = source;
            denied(Some(&p))
        }
    }
    #[test]
    fn query_override() {
        let m = Mock::new();
        let h = m.host();
        assert_eq!(
            call(
                &h,
                "review/pr-list?profile=other",
                Some(&user()),
                Some(body())
            ),
            Err(403)
        );
        m.idle()
    }
    #[test]
    fn body_override() {
        let m = Mock::new();
        let mut b = body();
        b["profile"] = "other".into();
        assert_eq!(post(&m.host(), b), Err(403));
        m.idle()
    }
    #[test]
    fn no_binding_override() {
        let m = Mock::new();
        let mut p = user();
        p.profile = None;
        assert_eq!(
            call(
                &m.host(),
                "review/pr-list?profile=other",
                Some(&p),
                Some(body())
            ),
            Err(403)
        );
        m.idle()
    }
    #[test]
    fn root_scope() {
        let m = Mock::new();
        let h = m.host();
        for path in ["/", "~/app2", "~/app/sub", "~/app/../app", "/other/app"] {
            assert_eq!(post(&h, json!({"path":path,"numbers":[1]})), Err(403));
            assert_eq!(
                call(
                    &h,
                    &format!("review/ship-info?path={path}"),
                    Some(&user()),
                    None
                ),
                Err(403)
            )
        }
        m.idle()
    }
    #[test]
    fn relative_path() {
        let m = Mock::new();
        assert_eq!(
            post(&m.host(), json!({"path":"app","numbers":[1]})),
            Err(400)
        );
        m.idle()
    }
    #[test]
    fn invalid_profile() {
        let m = Mock::new();
        for name in ["", "all", "x ", " x", "x\ny"] {
            assert!(matches!(
                GithubDashboard::new(name, Path::new(HOME), Path::new(ROOT), &m.repo, &m),
                Err(400)
            ))
        }
    }
    #[test]
    fn invalid_roots() {
        let m = Mock::new();
        for root in ["relative", "/", "/home/../root"] {
            assert!(matches!(
                GithubDashboard::new("dev", Path::new(HOME), Path::new(root), &m.repo, &m),
                Err(400)
            ))
        }
    }
    #[test]
    fn invalid_home() {
        let m = Mock::new();
        assert!(matches!(
            GithubDashboard::new("dev", Path::new("home"), Path::new(ROOT), &m.repo, &m),
            Err(400)
        ))
    }
    #[test]
    fn no_mutations() {
        let m = Mock::new();
        let h = m.host();
        for op in [
            "review/stage",
            "review/unstage",
            "review/revert",
            "review/create-pr",
            "review/commit",
            "branch/switch",
        ] {
            assert!(call(
                &h,
                op,
                Some(&user()),
                Some(
                    json!({"path":ROOT,"file":"doc","branch":"main","message":"test","push":false})
                )
            )
            .is_err())
        }
        m.idle()
    }
    #[test]
    fn no_preview_without_reader() {
        let m = Mock::new();
        assert!(call(&m.host(), PREVIEW, Some(&user()), None).is_err());
        m.idle()
    }
}
mod composition {
    use super::*;
    fn with_workspace(test: impl FnOnce(&dyn Host, &Mock)) {
        let m = Mock::new();
        let github = m.host();
        let inventory = Inventory::parse("main", "", "main", "", "", "");
        let review = Review::default();
        let local = GitReview {
            dashboard: GitDashboard {
                profile: "dev",
                home: Path::new(HOME),
                root: Path::new(ROOT),
                inventory: &inventory,
                changes: None,
            },
            review: &review,
        };
        let b = Budget::new(false);
        let previews = Previews::new("dev", &m, &b);
        let h = GitWorkspace::new(&local, &github, &previews).unwrap();
        test(&h, &m)
    }
    #[test]
    fn local() {
        with_workspace(|h, m| {
            assert_eq!(get(h, "branches?path=~/app")["branches"][0]["name"], "main");
            m.idle()
        })
    }
    #[test]
    fn local_review() {
        with_workspace(|h, m| {
            assert_eq!(get(h, "review/list?path=~/app")["files"], json!([]));
            m.idle()
        })
    }
    #[test]
    fn preview() {
        with_workspace(|h, m| {
            assert_eq!(get(h, PREVIEW)["title"], "Preview");
            assert_eq!(m.previews.load(Ordering::SeqCst), 1);
            assert_eq!(m.probes.load(Ordering::SeqCst), 0)
        })
    }
    #[test]
    fn auth() {
        with_workspace(|h, m| {
            assert_eq!(get(h, AUTH)["authenticated"], true);
            assert_eq!(m.probes.load(Ordering::SeqCst), 1)
        })
    }
    #[test]
    fn list() {
        with_workspace(|h, m| {
            assert_eq!(post(h, body()).unwrap()["prs"][0]["number"], 1);
            assert_eq!(m.queries.load(Ordering::SeqCst), 1)
        })
    }
    #[test]
    fn ship() {
        with_workspace(|h, m| {
            assert_eq!(get(h, SHIP)["pr"]["number"], 1);
            assert_eq!(m.views.load(Ordering::SeqCst), 1)
        })
    }
    #[test]
    fn still_denied() {
        with_workspace(|h, m| {
            assert!(call(h, LIST, None, Some(body())).is_err());
            m.idle()
        })
    }
    #[test]
    fn different_profile() {
        let m = Mock::new();
        let github = m.host();
        let inventory = Inventory::default();
        let review = Review::default();
        let local = GitReview {
            dashboard: GitDashboard {
                profile: "dev",
                home: Path::new(HOME),
                root: Path::new(ROOT),
                inventory: &inventory,
                changes: None,
            },
            review: &review,
        };
        let b = Budget::new(true);
        let previews = Previews::new("other", &m, &b);
        assert!(matches!(
            GitWorkspace::new(&local, &github, &previews),
            Err(403)
        ))
    }
    #[test]
    fn different_local_binding() {
        let m = Mock::new();
        let github = m.host();
        let inventory = Inventory::default();
        let review = Review::default();
        let b = Budget::new(true);
        let previews = Previews::new("dev", &m, &b);
        for (profile, home, root) in [
            ("other", HOME, ROOT),
            ("dev", "/other", ROOT),
            ("dev", HOME, "/other"),
        ] {
            let local = GitReview {
                dashboard: GitDashboard {
                    profile,
                    home: Path::new(home),
                    root: Path::new(root),
                    inventory: &inventory,
                    changes: None,
                },
                review: &review,
            };
            assert!(matches!(
                GitWorkspace::new(&local, &github, &previews),
                Err(403)
            ))
        }
    }
}
