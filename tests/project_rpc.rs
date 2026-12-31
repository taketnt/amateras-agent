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
        Transport::new(grant, "e", 1, json!({"sources":[],"parameters":[]})).unwrap(),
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
