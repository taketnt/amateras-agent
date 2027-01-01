#[path = "transfer/branches.rs"]
pub mod fixture;
use fixture::*;
#[path = "transfer/branch_client.rs"]
pub mod client;
use client::*;

const METHOD: &str = "session.mutate";
fn exercise(db: Connection, change: impl FnOnce(&mut Host, &mut Value), expected: Option<usize>) {
    let store = store(db);
    let mut host = Host::default();
    let mut t = link();
    let mut w = WithBranches {
        host: &mut host,
        runtime: &store,
        profile: "work",
        epoch: 4,
    };
    let r = rpc(
        &mut t,
        &mut w,
        "session.resume",
        json!({"session_id":root()}),
    );
    assert!(r.get("result").is_some(), "{r}");
    let mut p = params(json!({}));
    change(w.host, &mut p);
    let r = rpc(&mut t, &mut w, METHOD, p.clone());
    if let Some(n) = expected {
        assert_eq!(r["result"]["copied_messages"], n, "{r}");
        assert_eq!(r["result"]["operation"], "branch");
        assert_eq!(r["result"]["session_id"], root());
        assert_ne!(r["result"]["branched_session_id"], root());
        assert_eq!(r["result"]["revision"], 1);
        let again = rpc(&mut t, &mut w, METHOD, p);
        assert_eq!(again, r);
        assert_eq!(w.host.events, vec![r["result"].clone()]);
    } else {
        assert!(r.get("error").is_some(), "{r}");
        assert!(w.host.events.is_empty());
    }
    assert_eq!(
        store
            .has_mutation_receipt("owner", &root(), "copy")
            .unwrap(),
        expected.is_some()
    );
}
fn invalid(key: &str, value: Value) {
    exercise(database(), |_, p| p[key] = value, None)
}
#[test]
fn idle() {
    exercise(database(), |_, _| {}, Some(0))
}
#[test]
fn running() {
    let db = database();
    let row = append(&db, &root(), json!({"role":"user"}));
    admit(&db, &root(), "started", Some(row));
    append(&db, &root(), json!({"role":"assistant"}));
    exercise(db, |_, _| {}, Some(1))
}
#[test]
fn active_requested() {
    let db = database();
    admit(&db, &root(), "started", Some(0));
    let id = append(&db, &root(), json!({"role":"user"}));
    exercise(
        db,
        |_, p| p["payload"]["through_message_id"] = id.into(),
        None,
    )
}
#[test]
fn replay_conflict() {
    let db = store(database());
    let mut h = Host::default();
    let p = params(json!({"title":"one"}));
    let result = direct(&db, &mut h, &p).unwrap();
    assert!(direct(&db, &mut h, &params(json!({"title":"two"}))).is_err());
    assert_eq!(direct(&db, &mut h, &p).unwrap(), result);
    assert_eq!(h.events.len(), 1)
}
#[test]
fn owner_check_before_replay() {
    let db = store(database());
    let mut h = Host::default();
    let p = params(json!({}));
    direct(&db, &mut h, &p).unwrap();
    h.revoked = true;
    assert!(direct(&db, &mut h, &p).is_err());
    assert_eq!(h.events.len(), 1)
}
#[test]
fn prior_to_attach() {
    let db = store(database());
    let mut host = Host::default();
    let mut t = link();
    let mut w = WithBranches {
        host: &mut host,
        runtime: &db,
        profile: "work",
        epoch: 4,
    };
    let r = rpc(&mut t, &mut w, METHOD, params(json!({})));
    assert!(r.get("error").is_some());
    assert_eq!(w.host.checks.get(), 0)
}
#[test]
fn wrong_profile() {
    let db = store(database());
    let mut h = Host::default();
    let a = actor(&["read", "create", "control"]);
    assert_eq!(
        branch_session(&db, 4, "other", &a, &params(json!({})), &mut h)
            .unwrap_err()
            .reason,
        "permission_denied"
    );
    assert_eq!(h.checks.get(), 0)
}
#[test]
fn stale_epoch() {
    let db = store(database());
    let mut h = Host::default();
    let a = actor(&["read", "create", "control"]);
    assert_eq!(
        branch_session(&db, 3, "work", &a, &params(json!({})), &mut h)
            .unwrap_err()
            .reason,
        "stale_epoch"
    );
    assert!(h.events.is_empty())
}
#[test]
fn revoked() {
    exercise(database(), |h, _| h.revoked = true, None)
}
#[test]
fn denied_on_first() {
    exercise(database(), |h, _| h.deny_at = Some(1), None)
}
#[test]
fn denied_after_prepare() {
    exercise(database(), |h, _| h.deny_at = Some(2), None)
}
#[test]
fn foreign_principal() {
    let db = database();
    db.execute(
        "UPDATE state_meta SET value=json_set(value,'$.principal_id','other')",
        [],
    )
    .unwrap();
    exercise(db, |_, _| {}, None)
}
#[test]
fn unknown_turn() {
    let db = database();
    admit(&db, &root(), "unknown", None);
    exercise(db, |_, _| {}, None)
}
#[test]
fn lease() {
    let db = database();
    append(&db, &root(), json!({"role":"user"}));
    db.execute(
        "INSERT INTO session_turn_leases VALUES(?,'worker',0,9e12)",
        [root()],
    )
    .unwrap();
    exercise(db, |_, _| {}, Some(0))
}
#[test]
fn wrong_route() {
    let db = database();
    db.execute(
        "UPDATE state_meta SET value=json_set(value,'$.route','elsewhere')",
        [],
    )
    .unwrap();
    exercise(db, |_, _| {}, None)
}
mod expected_revision {
    use super::*;
    #[test]
    fn null() {
        invalid("expected_revision", json!(null))
    }
    #[test]
    fn negative() {
        invalid("expected_revision", json!(-1))
    }
    #[test]
    fn integer() {
        invalid("expected_revision", json!(1))
    }
    #[test]
    fn fraction() {
        invalid("expected_revision", json!(1.1))
    }
    #[test]
    fn text() {
        invalid("expected_revision", json!("0"))
    }
    #[test]
    fn boolean() {
        invalid("expected_revision", json!(false))
    }
    #[test]
    fn array() {
        invalid("expected_revision", json!([]))
    }
    #[test]
    fn object() {
        invalid("expected_revision", json!({}))
    }
}
mod expected_generation {
    use super::*;
    #[test]
    fn null() {
        invalid("expected_generation", json!(null))
    }
    #[test]
    fn negative() {
        invalid("expected_generation", json!(-1))
    }
    #[test]
    fn integer() {
        invalid("expected_generation", json!(2))
    }
    #[test]
    fn fraction() {
        invalid("expected_generation", json!(0.1))
    }
    #[test]
    fn text() {
        invalid("expected_generation", json!("0"))
    }
    #[test]
    fn boolean() {
        invalid("expected_generation", json!(true))
    }
    #[test]
    fn array() {
        invalid("expected_generation", json!([]))
    }
    #[test]
    fn object() {
        invalid("expected_generation", json!({}))
    }
}
mod request_id {
    use super::*;
    #[test]
    fn null() {
        invalid("request_id", json!(null))
    }
    #[test]
    fn empty() {
        invalid("request_id", json!(""))
    }
    #[test]
    fn blank() {
        invalid("request_id", json!("　"))
    }
    #[test]
    fn integer() {
        invalid("request_id", json!(3))
    }
    #[test]
    fn array() {
        invalid("request_id", json!([]))
    }
    #[test]
    fn object() {
        invalid("request_id", json!({}))
    }
    #[test]
    fn boolean() {
        invalid("request_id", json!(false))
    }
}
mod session_id {
    use super::*;
    #[test]
    fn null() {
        invalid("session_id", json!(null))
    }
    #[test]
    fn empty() {
        invalid("session_id", json!(""))
    }
    #[test]
    fn text() {
        invalid("session_id", json!("other"))
    }
    #[test]
    fn integer() {
        invalid("session_id", json!(9))
    }
    #[test]
    fn array() {
        invalid("session_id", json!([]))
    }
    #[test]
    fn object() {
        invalid("session_id", json!({}))
    }
}
mod payload {
    use super::*;
    #[test]
    fn null() {
        invalid("payload", json!(null))
    }
    #[test]
    fn boolean() {
        invalid("payload", json!(true))
    }
    #[test]
    fn empty() {
        invalid("payload", json!(""))
    }
    #[test]
    fn integer() {
        invalid("payload", json!(1))
    }
    #[test]
    fn array() {
        invalid("payload", json!([]))
    }
}
#[test]
fn injected_profile() {
    invalid("profile", json!("x"))
}
#[test]
fn injected_subject() {
    invalid("subject", json!("x"))
}
#[test]
fn injected_principal_id() {
    invalid("principal_id", json!("x"))
}
#[test]
fn injected_prepared() {
    invalid("prepared", json!("x"))
}
#[test]
fn injected_snapshot() {
    invalid("snapshot", json!("x"))
}
#[test]
fn injected_child() {
    invalid("child", json!("x"))
}
#[test]
fn injected_route() {
    invalid("route", json!("x"))
}
#[test]
fn injected_source() {
    invalid("source", json!("x"))
}
#[test]
fn injected_policy() {
    invalid("policy", json!("x"))
}
#[test]
fn injected_cwd() {
    invalid("cwd", json!("x"))
}
#[test]
fn injected_config_secret_ref() {
    invalid("config_secret_ref", json!("x"))
}
#[test]
fn injected_toolsets() {
    invalid("toolsets", json!("x"))
}
#[test]
fn injected_owner_epoch() {
    invalid("owner_epoch", json!("x"))
}
#[test]
fn injected_admission_id() {
    invalid("admission_id", json!("x"))
}
#[test]
fn fallback_rename() {
    let db = store(database());
    let mut h = Host::default();
    let mut w = WithBranches {
        host: &mut h,
        runtime: &db,
        profile: "work",
        epoch: 4,
    };
    let mut p = params(json!({}));
    p["operation"] = "rename".into();
    assert_eq!(
        w.call(&actor(&["read"]), METHOD, &p).unwrap_err().reason,
        "host_fallback"
    );
    assert_eq!(w.host.checks.get(), 0)
}
#[test]
fn fallback_compress() {
    let db = store(database());
    let mut h = Host::default();
    let mut w = WithBranches {
        host: &mut h,
        runtime: &db,
        profile: "work",
        epoch: 4,
    };
    let mut p = params(json!({}));
    p["operation"] = "compress".into();
    assert_eq!(
        w.call(&actor(&["read"]), METHOD, &p).unwrap_err().reason,
        "host_fallback"
    );
    assert_eq!(w.host.checks.get(), 0)
}
#[test]
fn fallback_model() {
    let db = store(database());
    let mut h = Host::default();
    let mut w = WithBranches {
        host: &mut h,
        runtime: &db,
        profile: "work",
        epoch: 4,
    };
    let mut p = params(json!({}));
    p["operation"] = "model".into();
    assert_eq!(
        w.call(&actor(&["read"]), METHOD, &p).unwrap_err().reason,
        "host_fallback"
    );
    assert_eq!(w.host.checks.get(), 0)
}
#[test]
fn fallback_reasoning() {
    let db = store(database());
    let mut h = Host::default();
    let mut w = WithBranches {
        host: &mut h,
        runtime: &db,
        profile: "work",
        epoch: 4,
    };
    let mut p = params(json!({}));
    p["operation"] = "reasoning".into();
    assert_eq!(
        w.call(&actor(&["read"]), METHOD, &p).unwrap_err().reason,
        "host_fallback"
    );
    assert_eq!(w.host.checks.get(), 0)
}
#[test]
fn fallback_editor_mcp() {
    let db = store(database());
    let mut h = Host::default();
    let mut w = WithBranches {
        host: &mut h,
        runtime: &db,
        profile: "work",
        epoch: 4,
    };
    let mut p = params(json!({}));
    p["operation"] = "editor_mcp".into();
    assert_eq!(
        w.call(&actor(&["read"]), METHOD, &p).unwrap_err().reason,
        "host_fallback"
    );
    assert_eq!(w.host.checks.get(), 0)
}
#[test]
fn fallback_archive() {
    let db = store(database());
    let mut h = Host::default();
    let mut w = WithBranches {
        host: &mut h,
        runtime: &db,
        profile: "work",
        epoch: 4,
    };
    let mut p = params(json!({}));
    p["operation"] = "archive".into();
    assert_eq!(
        w.call(&actor(&["read"]), METHOD, &p).unwrap_err().reason,
        "host_fallback"
    );
    assert_eq!(w.host.checks.get(), 0)
}
#[test]
fn fallback_reset() {
    let db = store(database());
    let mut h = Host::default();
    let mut w = WithBranches {
        host: &mut h,
        runtime: &db,
        profile: "work",
        epoch: 4,
    };
    let mut p = params(json!({}));
    p["operation"] = "reset".into();
    assert_eq!(
        w.call(&actor(&["read"]), METHOD, &p).unwrap_err().reason,
        "host_fallback"
    );
    assert_eq!(w.host.checks.get(), 0)
}
#[test]
fn fallback_sidebar() {
    let db = store(database());
    let mut h = Host::default();
    let mut w = WithBranches {
        host: &mut h,
        runtime: &db,
        profile: "work",
        epoch: 4,
    };
    let mut p = params(json!({}));
    p["operation"] = "sidebar".into();
    assert_eq!(
        w.call(&actor(&["read"]), METHOD, &p).unwrap_err().reason,
        "host_fallback"
    );
    assert_eq!(w.host.checks.get(), 0)
}
#[test]
fn fallback_workspace() {
    let db = store(database());
    let mut h = Host::default();
    let mut w = WithBranches {
        host: &mut h,
        runtime: &db,
        profile: "work",
        epoch: 4,
    };
    let mut p = params(json!({}));
    p["operation"] = "workspace".into();
    assert_eq!(
        w.call(&actor(&["read"]), METHOD, &p).unwrap_err().reason,
        "host_fallback"
    );
    assert_eq!(w.host.checks.get(), 0)
}
#[test]
fn fallback_rewind() {
    let db = store(database());
    let mut h = Host::default();
    let mut w = WithBranches {
        host: &mut h,
        runtime: &db,
        profile: "work",
        epoch: 4,
    };
    let mut p = params(json!({}));
    p["operation"] = "rewind".into();
    assert_eq!(
        w.call(&actor(&["read"]), METHOD, &p).unwrap_err().reason,
        "host_fallback"
    );
    assert_eq!(w.host.checks.get(), 0)
}
#[test]
fn fallback_import() {
    let db = store(database());
    let mut h = Host::default();
    let mut w = WithBranches {
        host: &mut h,
        runtime: &db,
        profile: "work",
        epoch: 4,
    };
    let mut p = params(json!({}));
    p["operation"] = "import".into();
    assert_eq!(
        w.call(&actor(&["read"]), METHOD, &p).unwrap_err().reason,
        "host_fallback"
    );
    assert_eq!(w.host.checks.get(), 0)
}
#[test]
fn fallback_edit_policy() {
    let db = store(database());
    let mut h = Host::default();
    let mut w = WithBranches {
        host: &mut h,
        runtime: &db,
        profile: "work",
        epoch: 4,
    };
    let mut p = params(json!({}));
    p["operation"] = "edit_policy".into();
    assert_eq!(
        w.call(&actor(&["read"]), METHOD, &p).unwrap_err().reason,
        "host_fallback"
    );
    assert_eq!(w.host.checks.get(), 0)
}
#[test]
fn fallback_delete() {
    let db = store(database());
    let mut h = Host::default();
    let mut w = WithBranches {
        host: &mut h,
        runtime: &db,
        profile: "work",
        epoch: 4,
    };
    let mut p = params(json!({}));
    p["operation"] = "delete".into();
    assert_eq!(
        w.call(&actor(&["read"]), METHOD, &p).unwrap_err().reason,
        "host_fallback"
    );
    assert_eq!(w.host.checks.get(), 0)
}
#[test]
fn fallback_unknown() {
    let db = store(database());
    let mut h = Host::default();
    let mut w = WithBranches {
        host: &mut h,
        runtime: &db,
        profile: "work",
        epoch: 4,
    };
    let mut p = params(json!({}));
    p["operation"] = "unknown".into();
    assert_eq!(
        w.call(&actor(&["read"]), METHOD, &p).unwrap_err().reason,
        "host_fallback"
    );
    assert_eq!(w.host.checks.get(), 0)
}
#[test]
fn lacks_read_create_control() {
    let db = store(database());
    let mut h = Host::default();
    let a = actor(&[]);
    assert!(branch_session(&db, 4, "work", &a, &params(json!({})), &mut h).is_err());
    assert_eq!(h.checks.get(), 0)
}
#[test]
fn lacks_create_control() {
    let db = store(database());
    let mut h = Host::default();
    let a = actor(&["read"]);
    assert!(branch_session(&db, 4, "work", &a, &params(json!({})), &mut h).is_err());
    assert_eq!(h.checks.get(), 0)
}
#[test]
fn lacks_read_control() {
    let db = store(database());
    let mut h = Host::default();
    let a = actor(&["create"]);
    assert!(branch_session(&db, 4, "work", &a, &params(json!({})), &mut h).is_err());
    assert_eq!(h.checks.get(), 0)
}
#[test]
fn lacks_control() {
    let db = store(database());
    let mut h = Host::default();
    let a = actor(&["read", "create"]);
    assert!(branch_session(&db, 4, "work", &a, &params(json!({})), &mut h).is_err());
    assert_eq!(h.checks.get(), 0)
}
#[test]
fn lacks_read_create() {
    let db = store(database());
    let mut h = Host::default();
    let a = actor(&["control"]);
    assert!(branch_session(&db, 4, "work", &a, &params(json!({})), &mut h).is_err());
    assert_eq!(h.checks.get(), 0)
}
#[test]
fn lacks_create() {
    let db = store(database());
    let mut h = Host::default();
    let a = actor(&["read", "control"]);
    assert!(branch_session(&db, 4, "work", &a, &params(json!({})), &mut h).is_err());
    assert_eq!(h.checks.get(), 0)
}
#[test]
fn lacks_read() {
    let db = store(database());
    let mut h = Host::default();
    let a = actor(&["create", "control"]);
    assert!(branch_session(&db, 4, "work", &a, &params(json!({})), &mut h).is_err());
    assert_eq!(h.checks.get(), 0)
}
