use amateras_agent::{
    gateway::runtime_bootstrap::Grant,
    hermes_cli::projects_db,
    tui_gateway::{
        methods_projects::Projects, project_tree_paging::decode, session_transports::Transport,
    },
};
use rusqlite::Connection;
use serde_json::{json, Value};
fn context() -> (Connection, Transport) {
    let mut db = Connection::open_in_memory().unwrap();
    projects_db::init_db(&mut db).unwrap();
    let grant = Grant {
        subject: "local".into(),
        profile_id: "default".into(),
        instance_id: "test".into(),
        purpose: "interactive".into(),
        scope: "host".into(),
        via: None,
        refuse_restart_wait: false,
        capabilities: ["read", "submit", "control", "approve", "respond", "create"]
            .into_iter()
            .map(|s| format!("session:{s}"))
            .collect(),
    };
    (
        db,
        Transport::new(grant, "e", 1, json!({"sources":["tui"],"parameters":[]})).unwrap(),
    )
}
fn req(m: &str, p: Value) -> Value {
    json!({"jsonrpc":"2.0","id":1,"method":format!("projects.{m}"),"params":p})
}
fn call(t: &mut Transport, h: &mut Projects, m: &str, p: Value) -> Value {
    let mut response = t.dispatch(h, &req(m, p));
    assert!(response.get("result").is_some(), "{m} {response}");
    response["result"].take()
}
#[test]
fn project_mutations_resolve_slug_and_active_id() {
    let (mut db, mut t) = context();
    let mut h = Projects::new(&mut db, "local", "/work", true).unwrap();
    let mut rpc = |m: &str, p: Value| call(&mut t, &mut h, m, p);
    let project = rpc(
        "create",
        json!({"name":"Example","description":"日本語","slug":"sample","folders":["/work"],"use":true}),
    );
    let id = &project["project"]["id"];
    assert_eq!(rpc("list", json!({}))["active_id"], *id);
    assert_eq!(
        rpc("get", json!({"id":"sample"}))["project"]["description"],
        "日本語"
    );
    assert_eq!(
        rpc("update", json!({"id":id,"name":"Edited"}))["project"]["name"],
        "Edited"
    );
    assert_eq!(
        rpc("add_folder", json!({"id":id,"path":"/other"}))["project"]["folders"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        rpc("set_primary", json!({"id":id,"path":"/other"}))["project"]["primary_path"],
        "/other"
    );
    assert_eq!(
        rpc("for_cwd", json!({"cwd":"/other/src"}))["project"]["id"],
        *id
    );
    rpc("remove_folder", json!({"id":id,"path":"/work"}));
    assert_eq!(
        rpc("set_agents", json!({"id":id,"agents":["default","demo"]}))["project"]["agents"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(rpc("set_active", json!({}))["active_id"], Value::Null);
    assert_eq!(
        rpc("archive", json!({"id":id}))["projects"][0]["archived"],
        true
    );
    assert_eq!(
        rpc("archive", json!({"id":id,"restore":true}))["projects"][0]["archived"],
        false
    );
    assert_eq!(rpc("delete", json!({"id":id}))["projects"], json!([]));
}
#[test]
fn project_rows_are_scoped_before_paging() {
    let (mut db, mut t) = context();
    let mut h = Projects::new(&mut db, "local", "/work", true).unwrap();
    let project = call(
        &mut t,
        &mut h,
        "create",
        json!({"name":"Example","folders":["/work"]}),
    );
    let id = &project["project"]["id"];
    h.replace_sessions(vec![
        json!({"id":"a","last_active":1,"cwd":"/work","_lineage_ids":["root"],"title":"日本語"}),
        json!({"id":"b","last_active":2,"project_id":id,"input_tokens":2}),
        json!({"id":"c","last_active":2,"cwd":"/work/src","output_tokens":1}),
        json!({"id":"other","cwd":"/workspace"}),
    ])
    .unwrap();
    assert!(h
        .replace_sessions(vec![json!({"id":"spoof","profile":"foreign"})])
        .is_err());
    let tree = call(
        &mut t,
        &mut h,
        "tree",
        json!({"per_project_limit":1,"pinned_ids":["root"]}),
    );
    let node = &tree["projects"][0];
    assert_eq!(node["totalTokens"], 3);
    assert_eq!(node["sessionCount"], 3);
    assert_eq!(node["sessionIds"], json!(["c", "a"]));
    assert_eq!(node["shelfSessions"][0]["title"], "日本語");
    let cursor = &node["nextCursor"];
    assert!(decode(cursor.as_str().unwrap(), "other").is_err());
    let second = call(
        &mut t,
        &mut h,
        "project_sessions",
        json!({"project_id":id,"limit":1,"cursor":cursor}),
    );
    assert_eq!(second["project"]["sessionIds"], json!(["b"]));
    assert_eq!(second["project"]["shelfSessions"], json!([]));
    let third = call(
        &mut t,
        &mut h,
        "project_sessions",
        json!({"project_id":id,"limit":1,"cursor":second["project"]["nextCursor"]}),
    );
    assert_eq!(third["project"]["sessionIds"], json!(["a"]));
    assert_eq!(third["project"]["hasMore"], false);
    let ids: Vec<_> = third["project"]["repos"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|repo| repo["groups"].as_array().unwrap())
        .flat_map(|group| group["sessions"].as_array().unwrap())
        .map(|s| s["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["a"])
}
#[test]
fn repository_records_are_cached_without_scanning() {
    let (mut db, mut t) = context();
    let mut h = Projects::new(&mut db, "local", "/work", true).unwrap();
    let result = call(
        &mut t,
        &mut h,
        "record_repos",
        json!({"repos":[{"root":"/work/repo","label":"Repo"}]}),
    );
    assert_eq!(result["accepted"], true);
    assert_eq!(
        call(&mut t, &mut h, "discover_repos", json!({"scan":false}))["repos"][0]["root"],
        "/work/repo"
    );
    assert!(t
        .dispatch(&mut h, &req("discover_repos", json!({"scan":true})))
        .get("error")
        .is_some())
}
#[test]
fn read_only_and_foreign_subjects_cannot_modify_projects() {
    let (mut db, mut t) = context();
    for (who, write, profile) in [
        ("local", false, "default"),
        ("another", true, "default"),
        ("local", true, "wrong"),
    ] {
        let mut h = Projects::new(&mut db, who, "/work", write).unwrap();
        let r = t.dispatch(
            &mut h,
            &req("create", json!({"name":"x","profile":profile})),
        );
        assert!(r.get("error").is_some())
    }
    assert!(projects_db::list_projects(&db, true).unwrap().is_empty())
}

mod sidebar {
    use super::*;
    use amateras_agent::tui_gateway::project_tree::build;
    fn tree(rows: Vec<Value>) -> Value {
        build(&[], None, &rows, &json!({})).unwrap()
    }
    #[test]
    fn detached_and_missing_ownership() {
        let p = json!({"id":"p","name":"Explicit","folders":[{"path":"/work"}]});
        let rows = [
            json!({"id":"a","project_id":"","cwd":"/work/src"}),
            json!({"id":"b","cwd":"/work/src","project_id":"gone"}),
            json!({"id":"c","git_repo_root":"/work/git"}),
            json!({"id":"d"}),
            json!({"id":"e","cwd":"/workbench"}),
            json!({"id":"f","project_id":"p"}),
        ];
        let v = build(&[p], None, &rows, &json!({})).unwrap();
        let nodes = &v["projects"];
        assert_eq!(nodes[0]["isNoProject"], true);
        assert_eq!(nodes[0]["sessionIds"], json!(["d", "a"]));
        assert_eq!(nodes[1]["sessionIds"], json!(["f", "c", "b"]));
        assert_eq!(nodes[2]["id"], "/workbench");
        assert_eq!(nodes[2]["isAuto"], true);
        assert_eq!(v["scoped_session_ids"].as_array().unwrap().len(), 6);
    }
    #[test]
    fn deepest_folder_then_cwd_then_first_owner() {
        let ps = [
            json!({"id":"first","name":"One","folders":[{"path":"/a"}]}),
            json!({"id":"second","name":"Two","folders":[{"path":"/a/b"},{"path":"/other"}]}),
            json!({"id":"third","name":"Three","folders":[{"path":"/a/b"}]}),
        ];
        let rows = [
            json!({"id":"a","cwd":"/a","git_repo_root":"/a/b/git"}),
            json!({"id":"b","cwd":"/a/src","git_repo_root":"/other"}),
            json!({"id":"c","cwd":"/other","project_id":"first"}),
        ];
        let v = build(&ps, None, &rows, &json!({})).unwrap();
        assert_eq!(v["projects"][0]["sessionIds"], json!(["c", "b"]));
        assert_eq!(v["projects"][1]["sessionIds"], json!(["a"]));
        assert_eq!(v["projects"][2]["repos"][0]["path"], "/a/b");
    }
    #[test]
    fn normalized_windows_roots_keep_branch_case() {
        let v = tree(vec![
            json!({"id":"1","git_repo_root":"C:/Repo/","git_branch":"Fix"}),
            json!({"id":"2","git_repo_root":r"c:\repo","git_branch":"fix"}),
            json!({"id":"3","git_repo_root":"C:/REPO","git_branch":"main"}),
        ]);
        assert_eq!(v["projects"].as_array().unwrap().len(), 1);
        let repo = &v["projects"][0]["repos"][0];
        assert_eq!(repo["sessionCount"], 3);
        assert_eq!(repo["groups"].as_array().unwrap().len(), 3);
        assert_eq!(repo["groups"][0]["label"], "main");
    }
    #[test]
    fn branch_kanban_and_directory_groups() {
        let rows = [
            json!({"id":"a","git_repo_root":"/a/repo","last_active":1}),
            json!({"id":"b","git_repo_root":"/a/repo","git_branch":"main"}),
            json!({"id":"c","git_repo_root":"/a/repo","git_branch":"feat","last_active":8}),
            json!({"id":"d","cwd":"/a/repo/.worktrees/t_aa","last_active":12}),
            json!({"id":"e","cwd":"/a/repo/.worktrees/t_032","git_repo_root":"/a/repo"}),
            json!({"id":"f","cwd":"/a/repo-wt-try","last_active":10}),
            json!({"id":"g","cwd":"/a/repo/.worktrees/t_user"}),
        ];
        let v = build(&[], None, &rows, &json!({"project_id":"/a/repo","limit":2})).unwrap();
        let p = &v["project"];
        assert_eq!(p["sessionCount"], 6);
        let groups = &p["repos"][0]["groups"];
        assert_eq!(groups[0]["id"], "/a/repo::branch::main");
        assert_eq!(groups[0]["sessionCount"], 2);
        assert_eq!(groups[0]["sessions"], json!([]));
        assert_eq!(groups[1]["label"], "try");
        assert_eq!(groups[2]["label"], "feat");
        assert_eq!(groups[3]["isKanban"], true);
        assert_eq!(groups[3]["sessionCount"], 2);
        assert_eq!(groups[3]["sessions"][0]["id"], "d");
        let g = build(
            &[],
            None,
            &rows,
            &json!({"project_id":"/a/repo/.worktrees/t_user"}),
        )
        .unwrap();
        assert_eq!(g["project"]["repos"][0]["groups"][0]["isGit"], false);
    }
    #[test]
    fn labels_expand_only_for_colliding_auto_projects() {
        let v = tree(vec![
            json!({"id":"1","cwd":"/a/src/repo"}),
            json!({"id":"2","cwd":"/b/src/repo"}),
            json!({"id":"3","cwd":"/c/demo"}),
        ]);
        let labels = v["projects"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n["label"].as_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(labels, ["a/src/repo", "b/src/repo", "demo"]);
    }
    #[test]
    fn filtered_sources_do_not_consume_window_or_reveal_ids() {
        let mut rows = vec![
            json!({"id":"a","cwd":"/a","last_active":1}),
            json!({"id":"b","cwd":"/a","last_active":2}),
            json!({"id":"b","cwd":"/b","last_active":1}),
            json!({"id":"archived","archived":true,"last_active":4}),
        ];
        for source in [
            "cron",
            "oneshot",
            "slack",
            "telegram",
            "kanban",
            "teams",
            "api_server",
            "line",
            "google_chat",
        ] {
            rows.push(json!({"id":source,"source":source,"last_active":3}));
        }
        let v = build(&[], None, &rows, &json!({"session_limit":1})).unwrap();
        assert_eq!(v["scoped_session_ids"], json!(["b"]));
        assert_eq!(v["projects"][0]["hasMore"], Value::Null);
        let v = build(&[], None, &rows, &json!({"per_project_limit":1})).unwrap();
        assert_eq!(v["projects"][0]["sessionCount"], 2);
        assert_eq!(v["scoped_session_ids"], json!(["b"]));
        assert_eq!(v["projects"][0]["hasMore"], true);
    }
    #[test]
    fn cursor_stays_with_its_project_and_resumes_after_insert() {
        let mut rows = vec![
            json!({"id":"1","cwd":"/a"}),
            json!({"id":"2","cwd":"/a"}),
            json!({"id":"3","cwd":"/b"}),
        ];
        let v = build(&[], None, &rows, &json!({"per_project_limit":1})).unwrap();
        let cursor = &v["projects"][0]["nextCursor"];
        rows.push(json!({"id":"4","cwd":"/a","last_active":2}));
        assert!(build(
            &[],
            None,
            &rows,
            &json!({"project_id":"/b","cursor":cursor})
        )
        .is_err());
        let r = build(
            &[],
            None,
            &rows,
            &json!({"project_id":"/a","cursor":cursor}),
        )
        .unwrap();
        assert_eq!(r["project"]["sessionIds"], json!(["1"]));
    }
}

mod inventory {
    use super::*;
    use amateras_agent::tui_gateway::methods_projects::DiscoveryPolicy;
    use std::{
        fs,
        path::PathBuf,
        sync::atomic::{AtomicUsize, Ordering},
    };
    struct Root(PathBuf);
    impl Root {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let path = std::env::temp_dir().join(format!(
                "inventory-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
        fn repo(&self, path: &str) {
            fs::create_dir_all(self.0.join(path).join(".git")).unwrap();
        }
        fn policy(&self, cfg: Value) -> DiscoveryPolicy {
            DiscoveryPolicy::new(&self.0, &self.0.join("work/state"), &cfg).unwrap()
        }
        fn host<'a>(&self, db: &'a mut Connection, cfg: Value) -> Projects<'a> {
            Projects::new(db, "local", "/work", true)
                .unwrap()
                .with_discovery(self.policy(cfg))
        }
    }
    impl Drop for Root {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }
    fn labels(v: &Value) -> Vec<&str> {
        v["repos"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["label"].as_str().unwrap())
            .collect()
    }
    #[test]
    fn scan_filters_hidden_state_exclusions_and_nested_repos() {
        let root = Root::new();
        for path in [
            "work/main",
            "work/main/nested",
            "work/packages/lib",
            "work/.hidden",
            "work/state/history",
            "work/node_modules/mod",
            "work/skip/repo",
            "work/skip-more",
            "off/outside",
        ] {
            root.repo(path);
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(root.0.join("off"), root.0.join("work/link")).unwrap();
        let (mut db, mut t) = context();
        let mut h = root.host(
            &mut db,
            json!({"repo_scan_roots":[" ~/work ","work"],"repo_scan_exclude_paths":["work/skip"]}),
        );
        let v = call(&mut t, &mut h, "discover_repos", json!({"scan":true}));
        assert_eq!(labels(&v), ["main", "lib", "skip-more"]);
        assert_eq!(v["discovery_policy"]["enabled"], true);
        assert_eq!(v["discovery_policy"]["roots"], json!(["~/work", "work"]));
        let tree = call(&mut t, &mut h, "tree", json!({}));
        assert_eq!(tree["projects"].as_array().unwrap().len(), 3);
        assert_eq!(tree["projects"][0]["sessionCount"], 0);
        assert_eq!(tree["projects"][0]["isAuto"], true);
    }
    #[test]
    fn missing_volume_merges_and_completed_empty_scan_clears() {
        let root = Root::new();
        root.repo("one/old");
        root.repo("two/stored");
        let (mut db, mut t) = context();
        let mut h = root.host(&mut db, json!({"roots":["one","two"]}));
        let scan = |t: &mut Transport, h: &mut Projects| {
            call(t, h, "discover_repos", json!({"scan":true}))
        };
        assert_eq!(labels(&scan(&mut t, &mut h)), ["old", "stored"]);
        fs::rename(root.0.join("two"), root.0.join("offline")).unwrap();
        root.repo("one/added");
        assert_eq!(labels(&scan(&mut t, &mut h)), ["added", "old", "stored"]);
        fs::create_dir(root.0.join("two")).unwrap();
        fs::rename(root.0.join("one"), root.0.join("gone")).unwrap();
        fs::create_dir(root.0.join("one")).unwrap();
        assert!(labels(&scan(&mut t, &mut h)).is_empty());
    }
    #[test]
    fn round_trip_replaces_only_matching_policy() {
        let root = Root::new();
        let (mut db, mut t) = context();
        let cfg = json!({"roots":["~/work","work/../work"],"exclude_paths":["work/skip"]});
        let mut h = root.host(&mut db, cfg);
        let policy = json!({"repo_scan_enabled":true,"repo_scan_roots":[root.0.join("work")],"repo_scan_exclude_paths":["~/work/skip"]});
        let result = call(
            &mut t,
            &mut h,
            "record_repos",
            json!({"repos":[{"root":root.0.join("work/one"),"label":"一"}],"discovery_policy":policy}),
        );
        assert_eq!(result["accepted"], true);
        for p in [
            json!({"repos":[]}),
            json!({"repos":[],"discovery_policy":{"roots":["elsewhere"]}}),
        ] {
            let r = call(&mut t, &mut h, "record_repos", p);
            assert_eq!(r["accepted"], false);
            assert_eq!(labels(&r), ["一"]);
        }
        for bad in [
            json!("relative"),
            json!(root.0.join("work/../other")),
            json!(root.0.join("work/skip/private")),
            json!(root.0.join("work/state/logs")),
        ] {
            let r = t.dispatch(
                &mut h,
                &req(
                    "record_repos",
                    json!({"repos":[root.0.join("work/valid"),bad],"discovery_policy":policy}),
                ),
            );
            assert!(r.get("error").is_some(), "{r}");
            assert_eq!(
                labels(&call(&mut t, &mut h, "discover_repos", json!({}))),
                ["一"]
            );
        }
        let r = call(
            &mut t,
            &mut h,
            "record_repos",
            json!({"repos":[],"discovery_policy":policy}),
        );
        assert_eq!(r["accepted"], true);
        assert!(labels(&r).is_empty());
    }
    #[test]
    fn disabled_cache_preserves_session_derived_counts() {
        let root = Root::new();
        let (mut db, mut t) = context();
        let mut h = root.host(&mut db, json!({}));
        let result = call(
            &mut t,
            &mut h,
            "record_repos",
            json!({"repos":["/work/a","/work/b"]}),
        );
        assert_eq!(result["accepted"], true);
        let mut h = root.host(&mut db, json!({"enabled":false}));
        h.replace_sessions(vec![
            json!({"id":"1","git_repo_root":"/work/b","started_at":4}),
            json!({"id":"2","git_repo_root":"/work/b","last_active":9}),
            json!({"id":"3","git_repo_root":"/work/z","last_active":10}),
        ])
        .unwrap();
        let v = call(&mut t, &mut h, "discover_repos", json!({"scan":true}));
        assert_eq!(labels(&v), ["z", "b"]);
        assert_eq!(v["repos"][1]["sessions"], 2);
        assert_eq!(v["repos"][1]["last_active"], 9.0);
        assert_eq!(
            call(&mut t, &mut h, "record_repos", json!({"repos":[]}))["accepted"],
            false
        );
        assert!(projects_db::list_discovered_repos(&db).unwrap().is_empty());
    }
    #[test]
    fn read_only_binding_never_scans_or_reconciles() {
        let root = Root::new();
        let (mut db, mut t) = context();
        projects_db::record_discovered_repos(
            &mut db,
            &[("/work/old".to_owned(), None)],
            true,
            Some("old"),
            true,
        )
        .unwrap();
        let mut h = Projects::new(&mut db, "local", "/work", false)
            .unwrap()
            .with_discovery(root.policy(json!({"roots":["work"]})));
        assert!(labels(&call(&mut t, &mut h, "discover_repos", json!({}))).is_empty());
        assert!(t
            .dispatch(&mut h, &req("discover_repos", json!({"scan":true})))
            .get("error")
            .is_some());
        assert_eq!(
            projects_db::get_discovery_policy_key(&db)
                .unwrap()
                .as_deref(),
            Some("old")
        );
        assert_eq!(projects_db::list_discovered_repos(&db).unwrap().len(), 1);
    }
    #[test]
    fn old_policy_cannot_replace_a_new_cache() {
        let root = Root::new();
        let (mut db, mut t) = context();
        let mut a = root.host(&mut db, json!({"roots":["a"]}));
        call(&mut t, &mut a, "discover_repos", json!({}));
        let old = projects_db::get_discovery_policy_key(&db).unwrap().unwrap();
        let mut b = root.host(&mut db, json!({"roots":["b"]}));
        call(
            &mut t,
            &mut b,
            "record_repos",
            json!({"repos":[root.0.join("b/new")],"discovery_policy":{"roots":["b"]}}),
        );
        assert!(
            projects_db::record_discovered_repos(&mut db, &[], true, Some(&old), true).is_err()
        );
        assert_eq!(
            projects_db::list_discovered_repos(&db).unwrap()[0]["label"],
            "new"
        );
    }

    #[test]
    fn negotiated_project_queries_share_the_connection() {
        use amateras_agent::gateway::session_controls::AuthorityConnection;
        use amateras_agent::tui_gateway::{
            method_ctx::Handler, methods_config::ProfilePreferences,
        };
        use amateras_terminal::{
            contracts::config_free_tier_control::{Preference, PreferenceValue},
            gateway_client::{Failure, GatewayClient, Socket},
        };
        use tungstenite::Message;
        struct Owner;
        impl Handler for Owner {
            fn owns(&self, _: &AuthorityConnection, _: &str) -> bool {
                false
            }
        }
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("ws://{}/api/ws", listener.local_addr().unwrap());
        let peer = std::thread::spawn(move || {
            let root = Root::new();
            let (stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .unwrap();
            let mut ws = tungstenite::accept(stream).unwrap();
            let (mut db, mut t) = context();
            t.advertise(&["durable-admission-v1", "local-cli-create-v1"])
                .unwrap();
            let mut projects = root.host(&mut db, json!({}));
            call(
                &mut t,
                &mut projects,
                "create",
                json!({"name":"Test","slug":"test","folders":["/work"]}),
            );
            projects
                .replace_sessions(vec![
                    json!({"id":"a","cwd":"/work/a","git_repo_root":"/work/a"}),
                ])
                .unwrap();
            let mut owner = Owner;
            let mut settings = ProfilePreferences::new("local", "default", &root.0)
                .unwrap()
                .mount(&mut owner);
            let mut h = projects.mount(&mut settings);
            ws.send(Message::text(t.ready().to_string())).unwrap();
            for m in [
                "runtime.describe",
                "projects.list",
                "projects.get",
                "projects.for_cwd",
                "projects.tree",
                "projects.project_sessions",
                "projects.discover_repos",
                "config.get",
            ] {
                let frame = ws.read().unwrap();
                let q: Value = serde_json::from_str(frame.to_text().unwrap()).unwrap();
                assert_eq!(q["method"], m);
                ws.send(Message::text(t.dispatch(&mut h, &q).to_string()))
                    .unwrap();
            }
        });
        let mut c = GatewayClient::new(Socket::explicit(&url).unwrap());
        assert!(matches!(c.projects(), Err(Failure::NotSent)));
        c.negotiate().unwrap();
        assert!(matches!(c.project_tree(0, &[]), Err(Failure::NotSent)));
        let list = c.projects().unwrap().into_value();
        let id = list["projects"][0]["id"].as_str().unwrap();
        assert_eq!(c.project("test").unwrap().value()["project"]["id"], id);
        assert_eq!(
            c.project_for_cwd(Some("/work/a")).unwrap().value()["project"]["id"],
            id
        );
        assert_eq!(
            c.project_tree(10, &[]).unwrap().value()["scoped_session_ids"],
            json!(["a"])
        );
        assert_eq!(
            c.project_sessions(id, 10, None, &[]).unwrap().value()["project"]["sessionCount"],
            1
        );
        assert_eq!(
            c.discovered_repos().unwrap().value()["repos"][0]["sessions"],
            1
        );
        assert_eq!(
            c.preference(None, Preference::Theme).unwrap(),
            PreferenceValue::Word("auto".into())
        );
        peer.join().unwrap();
    }
}
