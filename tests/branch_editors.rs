#[path = "transfer/branches.rs"]
pub mod fixture;
use fixture::*;
#[path = "transfer/branch_client.rs"]
pub mod client;
use client::*;

#[path = "transfer/temp.rs"]
mod temp;
use temp::Temp;
fn list() -> Value {
    json!([{"name":"stdio","command":"example","args":["PRIVATE"],"env":[]},{"name":"remote","type":"http","url":"https://invalid.example","headers":[{"name":"x","value":"PRIVATE"}]}])
}
fn request(servers: Value) -> Value {
    params(json!({"mcp_servers":servers}))
}
fn edit(db: &Connection, f: impl FnOnce(&mut Value)) {
    let raw: String = db
        .query_row("SELECT value FROM state_meta", [], |r| r.get(0))
        .unwrap();
    let mut v: Value = serde_json::from_str(&raw).unwrap();
    f(&mut v["policy"]);
    db.execute("UPDATE state_meta SET value=?", [v.to_string()])
        .unwrap();
}
fn parent(db: &Connection) {
    let scope = session_scope("work", &root());
    edit(db, |p| {
        p["editor_mcp_json"]=json!({"scope":scope,"fingerprint":fingerprint(&list()),"names":{"0":"old"},"schemas":[]}).to_string().into();
        p["toolsets"] = json!(["base", "mcp-old", "mcp-independent"]);
    })
}
fn persisted(tmp: &Temp, db: Connection) -> (SQLiteSessionRuntimeRepository, Connection) {
    let path = tmp.0.join("branch.db");
    db.execute("VACUUM INTO ?", [path.to_str().unwrap()])
        .unwrap();
    (
        store(Connection::open(&path).unwrap()),
        Connection::open(path).unwrap(),
    )
}
fn record(db: &Connection, sid: &str) -> Value {
    let raw: String = db
        .query_row(
            "SELECT value FROM state_meta WHERE key=?",
            [format!("{POLICY_PREFIX}{sid}")],
            |r| r.get(0),
        )
        .unwrap();
    serde_json::from_str(&raw).unwrap()
}
fn verify(mode: &str, indices: &[usize]) {
    let temp = Temp::new();
    let db = database();
    if mode != "explicit" {
        parent(&db)
    }
    let (store, reader) = persisted(&temp, db);
    let old = record(&reader, &root());
    let mut h = Host {
        borrowed: Some(list()),
        connected: indices.into(),
        ..Host::default()
    };
    let p = if mode == "inherit" {
        params(json!({}))
    } else {
        request(list())
    };
    let result = direct(&store, &mut h, &p).unwrap();
    let child = result["branched_session_id"].as_str().unwrap();
    assert_ne!(child, root());
    assert_eq!(h.installed, Some(list()));
    assert_eq!(record(&reader, &root()), old);
    let saved = record(&reader, child);
    assert_eq!(saved["policy"]["edit_approval_policy"], "ask");
    let manifest: Value =
        serde_json::from_str(saved["policy"]["editor_mcp_json"].as_str().unwrap()).unwrap();
    assert_eq!(manifest["scope"], session_scope("work", child));
    assert_ne!(manifest["scope"], session_scope("work", &root()));
    assert_eq!(manifest["fingerprint"], fingerprint(&list()));
    assert_eq!(manifest["names"].as_object().unwrap().len(), indices.len());
    assert_eq!(manifest["schemas"][0]["name"], "demo");
    let tools = saved["policy"]["toolsets"].as_array().unwrap();
    assert!(tools.contains(&json!("base")));
    assert!(!tools.contains(&json!("mcp-old")));
    assert_eq!(
        tools.contains(&json!("mcp-independent")),
        mode != "explicit"
    );
    for i in indices {
        let name = manifest["names"][i.to_string()].as_str().unwrap();
        assert!(tools.contains(&json!(format!("mcp-{name}"))));
    }
    assert_eq!(saved["policy"]["config_secret_ref"], "child-reference");
    let count: i64 = reader
        .query_row(
            "SELECT count(*) FROM state_meta WHERE instr(value,'PRIVATE')>0",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(count, 0);
    assert!(!result.to_string().contains("PRIVATE"));
    h.borrowed = None;
    h.fail = Some("unexpected");
    assert_eq!(direct(&store, &mut h, &p).unwrap(), result);
    assert_eq!(h.selected.get(), 1);
    assert_eq!(h.events.len(), 1);
}
#[test]
fn inherit_none() {
    verify("inherit", &[])
}
#[test]
fn inherit_0() {
    verify("inherit", &[0])
}
#[test]
fn inherit_1() {
    verify("inherit", &[1])
}
#[test]
fn inherit_0_1() {
    verify("inherit", &[0, 1])
}
#[test]
fn explicit_none() {
    verify("explicit", &[])
}
#[test]
fn explicit_0() {
    verify("explicit", &[0])
}
#[test]
fn explicit_1() {
    verify("explicit", &[1])
}
#[test]
fn explicit_0_1() {
    verify("explicit", &[0, 1])
}
#[test]
fn replace_none() {
    verify("replace", &[])
}
#[test]
fn replace_0() {
    verify("replace", &[0])
}
#[test]
fn replace_1() {
    verify("replace", &[1])
}
#[test]
fn replace_0_1() {
    verify("replace", &[0, 1])
}
#[test]
fn clear_selection() {
    let tmp = Temp::new();
    let db = database();
    parent(&db);
    let (s, r) = persisted(&tmp, db);
    let mut h = Host::default();
    let reply = direct(&s, &mut h, &request(json!([]))).unwrap();
    let saved = record(&r, reply["branched_session_id"].as_str().unwrap());
    assert!(saved["policy"]["editor_mcp_json"].is_null());
    assert_eq!(
        saved["policy"]["toolsets"],
        json!(["base", "mcp-independent"])
    );
}
#[test]
fn transports_in_retry_identity() {
    let db = store(database());
    let mut h = Host::default();
    let p = request(list());
    let first = direct(&db, &mut h, &p).unwrap();
    let mut changed = list();
    changed[0]["args"] = json!(["other"]);
    assert!(direct(&db, &mut h, &request(changed)).is_err());
    assert_eq!(direct(&db, &mut h, &p).unwrap(), first);
    assert_eq!(h.selected.get(), 1)
}
#[test]
fn invalid_connection_index() {
    let db = store(database());
    let mut h = Host {
        connected: vec![2],
        ..Host::default()
    };
    assert!(direct(&db, &mut h, &request(list())).is_err());
    assert!(h.events.is_empty());
    assert!(!db.has_mutation_receipt("owner", &root(), "copy").unwrap())
}
#[test]
fn owner_revoked_after_selection() {
    let db = store(database());
    let mut h = Host {
        deny_at: Some(2),
        ..Host::default()
    };
    assert!(direct(&db, &mut h, &request(list())).is_err());
    assert_eq!(h.selected.get(), 1);
    assert!(h.events.is_empty());
    assert!(!db.has_mutation_receipt("owner", &root(), "copy").unwrap())
}
#[test]
fn missing_parent_transports() {
    let db = database();
    parent(&db);
    let mut h = Host::default();
    assert_eq!(
        direct(&store(db), &mut h, &params(json!({})))
            .unwrap_err()
            .reason,
        "launch_credentials_unavailable"
    );
    assert_eq!(h.selected.get(), 0)
}
#[test]
fn replaced_parent_transports() {
    let db = database();
    parent(&db);
    let mut h = Host {
        borrowed: Some(json!([])),
        ..Host::default()
    };
    assert_eq!(
        direct(&store(db), &mut h, &params(json!({})))
            .unwrap_err()
            .reason,
        "launch_credentials_unavailable"
    );
    assert_eq!(h.selected.get(), 0)
}
fn rejected(db: Connection, p: Value) {
    let db = store(db);
    let mut h = Host::default();
    assert!(direct(&db, &mut h, &p).is_err());
    assert_eq!(h.selected.get(), 0);
    assert!(h.events.is_empty());
    assert!(!db.has_mutation_receipt("owner", &root(), "copy").unwrap());
}
#[test]
fn wrong_source() {
    let db = database();
    edit(&db, |p| p["source"] = "cli".into());
    rejected(db, request(list()))
}
#[test]
fn unknown_before_discovery() {
    let db = database();
    admit(&db, &root(), "unknown", None);
    rejected(db, request(list()))
}
#[test]
fn locked_before_discovery() {
    let db = database();
    db.execute(
        "INSERT INTO compression_locks VALUES(?,'worker',1,9e12)",
        [root()],
    )
    .unwrap();
    rejected(db, request(list()))
}
#[test]
fn live_before_discovery() {
    let db = database();
    admit(&db, &root(), "started", Some(0));
    append(&db, &root(), json!({"role":"user"}));
    let mut h = Host::default();
    let r = direct(&store(db), &mut h, &request(list())).unwrap();
    assert_eq!(r["copied_messages"], 0);
    assert_eq!(h.selected.get(), 1)
}

#[test]
fn invalid_null() {
    rejected(database(), request(json!(null)))
}
#[test]
fn invalid_string() {
    rejected(database(), request(json!("server")))
}
#[test]
fn invalid_boolean() {
    rejected(database(), request(json!(true)))
}
#[test]
fn invalid_number() {
    rejected(database(), request(json!(1)))
}
#[test]
fn invalid_map() {
    rejected(database(), request(json!({})))
}
#[test]
fn invalid_item() {
    rejected(database(), request(json!([null])))
}
#[test]
fn invalid_unnamed() {
    rejected(database(), request(json!([{"name":""}])))
}
#[test]
fn invalid_unsupported() {
    rejected(database(), request(json!([{"name":"a","type":"exec"}])))
}
#[test]
fn invalid_fake_digest() {
    rejected(database(), request(json!({"fingerprint":"a"})))
}
#[test]
fn invalid_duplicate() {
    rejected(
        database(),
        request(
            json!([{"name":"a","command":"x","args":[],"env":[]},{"name":"a","command":"y","args":[],"env":[]}]),
        ),
    )
}
mod invalid_name {
    use super::*;
    #[test]
    fn null() {
        let mut l = list();
        l[0]["name"] = json!(null);
        rejected(database(), request(l))
    }
    #[test]
    fn string() {
        let mut l = list();
        l[0]["name"] = json!("");
        rejected(database(), request(l))
    }
    #[test]
    fn number() {
        let mut l = list();
        l[0]["name"] = json!(1);
        rejected(database(), request(l))
    }
    #[test]
    fn boolean() {
        let mut l = list();
        l[0]["name"] = json!(false);
        rejected(database(), request(l))
    }
    #[test]
    fn empty_list() {
        let mut l = list();
        l[0]["name"] = json!([]);
        rejected(database(), request(l))
    }
    #[test]
    fn object() {
        let mut l = list();
        l[0]["name"] = json!({});
        rejected(database(), request(l))
    }
}
mod invalid_type {
    use super::*;
    #[test]
    fn null() {
        let mut l = list();
        l[0]["type"] = json!(null);
        rejected(database(), request(l))
    }
    #[test]
    fn string() {
        let mut l = list();
        l[0]["type"] = json!("x");
        rejected(database(), request(l))
    }
    #[test]
    fn boolean() {
        let mut l = list();
        l[0]["type"] = json!(true);
        rejected(database(), request(l))
    }
    #[test]
    fn number() {
        let mut l = list();
        l[0]["type"] = json!(1);
        rejected(database(), request(l))
    }
    #[test]
    fn empty_list() {
        let mut l = list();
        l[0]["type"] = json!([]);
        rejected(database(), request(l))
    }
    #[test]
    fn object() {
        let mut l = list();
        l[0]["type"] = json!({});
        rejected(database(), request(l))
    }
}
mod invalid_command {
    use super::*;
    #[test]
    fn null() {
        let mut l = list();
        l[0]["command"] = json!(null);
        rejected(database(), request(l))
    }
    #[test]
    fn number() {
        let mut l = list();
        l[0]["command"] = json!(1);
        rejected(database(), request(l))
    }
    #[test]
    fn boolean() {
        let mut l = list();
        l[0]["command"] = json!(true);
        rejected(database(), request(l))
    }
    #[test]
    fn empty_list() {
        let mut l = list();
        l[0]["command"] = json!([]);
        rejected(database(), request(l))
    }
    #[test]
    fn object() {
        let mut l = list();
        l[0]["command"] = json!({});
        rejected(database(), request(l))
    }
}
mod invalid_args {
    use super::*;
    #[test]
    fn null() {
        let mut l = list();
        l[0]["args"] = json!(null);
        rejected(database(), request(l))
    }
    #[test]
    fn number() {
        let mut l = list();
        l[0]["args"] = json!(1);
        rejected(database(), request(l))
    }
    #[test]
    fn string() {
        let mut l = list();
        l[0]["args"] = json!("x");
        rejected(database(), request(l))
    }
    #[test]
    fn object() {
        let mut l = list();
        l[0]["args"] = json!({});
        rejected(database(), request(l))
    }
    #[test]
    fn number_entry() {
        let mut l = list();
        l[0]["args"] = json!([1]);
        rejected(database(), request(l))
    }
    #[test]
    fn null_entry() {
        let mut l = list();
        l[0]["args"] = json!([null]);
        rejected(database(), request(l))
    }
}
mod invalid_env {
    use super::*;
    #[test]
    fn null() {
        let mut l = list();
        l[0]["env"] = json!(null);
        rejected(database(), request(l))
    }
    #[test]
    fn object() {
        let mut l = list();
        l[0]["env"] = json!({});
        rejected(database(), request(l))
    }
    #[test]
    fn boolean() {
        let mut l = list();
        l[0]["env"] = json!(true);
        rejected(database(), request(l))
    }
    #[test]
    fn string() {
        let mut l = list();
        l[0]["env"] = json!("x");
        rejected(database(), request(l))
    }
    #[test]
    fn key_only() {
        let mut l = list();
        l[0]["env"] = json!([{"name":"a"}]);
        rejected(database(), request(l))
    }
    #[test]
    fn value_only() {
        let mut l = list();
        l[0]["env"] = json!([{"value":"v"}]);
        rejected(database(), request(l))
    }
}
mod invalid_url {
    use super::*;
    #[test]
    fn null() {
        let mut l = list();
        l[1]["url"] = json!(null);
        rejected(database(), request(l))
    }
    #[test]
    fn number() {
        let mut l = list();
        l[1]["url"] = json!(1);
        rejected(database(), request(l))
    }
    #[test]
    fn boolean() {
        let mut l = list();
        l[1]["url"] = json!(true);
        rejected(database(), request(l))
    }
    #[test]
    fn object() {
        let mut l = list();
        l[1]["url"] = json!({});
        rejected(database(), request(l))
    }
    #[test]
    fn empty_list() {
        let mut l = list();
        l[1]["url"] = json!([]);
        rejected(database(), request(l))
    }
}
mod invalid_headers {
    use super::*;
    #[test]
    fn null() {
        let mut l = list();
        l[1]["headers"] = json!(null);
        rejected(database(), request(l))
    }
    #[test]
    fn object() {
        let mut l = list();
        l[1]["headers"] = json!({});
        rejected(database(), request(l))
    }
    #[test]
    fn boolean() {
        let mut l = list();
        l[1]["headers"] = json!(true);
        rejected(database(), request(l))
    }
    #[test]
    fn string() {
        let mut l = list();
        l[1]["headers"] = json!("x");
        rejected(database(), request(l))
    }
    #[test]
    fn key_only() {
        let mut l = list();
        l[1]["headers"] = json!([{"name":"k"}]);
        rejected(database(), request(l))
    }
    #[test]
    fn value_only() {
        let mut l = list();
        l[1]["headers"] = json!([{"value":"v"}]);
        rejected(database(), request(l))
    }
}
#[test]
fn parent_bad_json() {
    let db = database();
    edit(&db, |p| p["editor_mcp_json"] = json!("{"));
    rejected(db, params(json!({})))
}
#[test]
fn parent_array() {
    let db = database();
    edit(&db, |p| p["editor_mcp_json"] = json!("[]"));
    rejected(db, params(json!({})))
}
#[test]
fn parent_empty_object() {
    let db = database();
    edit(&db, |p| p["editor_mcp_json"] = json!("{}"));
    rejected(db, params(json!({})))
}
#[test]
fn parent_number() {
    let db = database();
    edit(&db, |p| p["editor_mcp_json"] = json!(4));
    rejected(db, params(json!({})))
}
#[test]
fn parent_nested() {
    let db = database();
    edit(&db, |p| p["editor_mcp_json"] = json!({}));
    rejected(db, params(json!({})))
}
#[test]
fn parent_missing_scope() {
    let db = database();
    edit(&db, |p| p["editor_mcp_json"] = json!("{\"names\":{}}"));
    rejected(db, params(json!({})))
}
#[test]
fn parent_blank_scope() {
    let db = database();
    edit(&db, |p| p["editor_mcp_json"] = json!("{\"scope\":\"\"}"));
    rejected(db, params(json!({})))
}
#[test]
fn parent_wrong_scope() {
    let db = database();
    edit(&db, |p| {
        p["editor_mcp_json"] = json!("{\"scope\":\"other\"}")
    });
    rejected(db, params(json!({})))
}
#[test]
fn fail_session_busy() {
    let db = store(database());
    let mut h = Host {
        fail: Some("session_busy"),
        ..Host::default()
    };
    let err = direct(&db, &mut h, &request(list())).unwrap_err();
    assert_eq!(err.reason, "session_busy");
    assert!(h.events.is_empty());
    assert!(!db.has_mutation_receipt("owner", &root(), "copy").unwrap())
}
#[test]
fn fail_invalid_params() {
    let db = store(database());
    let mut h = Host {
        fail: Some("invalid_params"),
        ..Host::default()
    };
    let err = direct(&db, &mut h, &request(list())).unwrap_err();
    assert_eq!(err.reason, "invalid_params");
    assert!(h.events.is_empty());
    assert!(!db.has_mutation_receipt("owner", &root(), "copy").unwrap())
}
#[test]
fn fail_launch_credentials_unavailable() {
    let db = store(database());
    let mut h = Host {
        fail: Some("launch_credentials_unavailable"),
        ..Host::default()
    };
    let err = direct(&db, &mut h, &request(list())).unwrap_err();
    assert_eq!(err.reason, "launch_credentials_unavailable");
    assert!(h.events.is_empty());
    assert!(!db.has_mutation_receipt("owner", &root(), "copy").unwrap())
}
#[test]
fn fail_private() {
    let db = store(database());
    let mut h = Host {
        fail: Some("private"),
        ..Host::default()
    };
    let err = direct(&db, &mut h, &request(list())).unwrap_err();
    assert_eq!(err.reason, "runtime_coordination_required");
    assert!(h.events.is_empty());
    assert!(!db.has_mutation_receipt("owner", &root(), "copy").unwrap())
}
fn race(sql: &'static str) {
    let temp = Temp::new();
    let (db, reader) = persisted(&temp, database());
    let mut h = Host {
        during: Some(Box::new(move || reader.execute_batch(sql).unwrap())),
        ..Host::default()
    };
    let result = direct(&db, &mut h, &request(list()));
    assert!(result.is_err(), "{result:?}");
    assert_eq!(h.selected.get(), 1);
    assert!(h.events.is_empty());
    assert!(h.installed.is_none());
    assert!(!db.has_mutation_receipt("owner", &root(), "copy").unwrap());
}
#[test]
fn concurrent_epoch() {
    race("UPDATE runtime_epoch SET epoch=5")
}
#[test]
fn concurrent_revision() {
    race("UPDATE sessions SET runtime_revision=2")
}
#[test]
fn concurrent_generation() {
    race("UPDATE sessions SET runtime_generation=2")
}
#[test]
fn concurrent_source() {
    race("UPDATE state_meta SET value=json_set(value,'$.policy.source','cli')")
}
#[test]
fn concurrent_model() {
    race("UPDATE state_meta SET value=json_set(value,'$.policy.model','other')")
}
#[test]
fn concurrent_profile() {
    race("UPDATE state_meta SET value=json_set(value,'$.profile_id','other')")
}
#[test]
fn concurrent_route() {
    race("UPDATE state_meta SET value=json_set(value,'$.route','other')")
}
#[test]
fn concurrent_lock() {
    race("INSERT INTO compression_locks SELECT id,'x',0,9e12 FROM sessions")
}
#[test]
fn concurrent_worker() {
    race("INSERT INTO worker_executions SELECT 'x',id,'child',4,1,'unknown','hash',0 FROM sessions")
}
#[test]
fn concurrent_retire() {
    race("DELETE FROM state_meta")
}
#[test]
fn late_claim() {
    let temp = Temp::new();
    let initial = database();
    let id = append(
        &initial,
        &root(),
        json!({"role":"assistant","content":"prior"}),
    );
    let (db, reader) = persisted(&temp, initial);
    let mut h = Host {
        during: Some(Box::new(move || {
            admit(&reader, &root(), "started", Some(id));
            append(&reader, &root(), json!({"role":"user","content":"new"}));
        })),
        ..Host::default()
    };
    let reply = direct(&db, &mut h, &request(list())).unwrap();
    assert_eq!(reply["copied_messages"], 1);
    assert_eq!(h.events.len(), 1);
}
