#[path = "transfer/branches.rs"]
pub mod fixture;
#[path = "transfer/reset.rs"]
pub mod reset;
use amateras_agent::persistence::{
    authority::bindings::SessionBindingRepository,
    core::{fences::AuthorityEpoch, identity::SessionId},
    sqlite::authority::bindings::SQLiteSessionBindingRepository,
};
use fixture::*;
use reset::*;
fn chain(n: usize) -> Connection {
    let db = ready();
    for i in 0..n {
        compress(&db, &format!("tip-{i}"))
    }
    db
}
mod binding {
    use super::*;
    fn check(n: usize, case: &str) {
        let db = chain(n);
        let prev = saved(&db);
        let parent = prev["entry"]["session_id"].as_str().unwrap();
        let mut next = prev["entry"].clone();
        next["session_id"] = json!("new-child");
        next["is_fresh_reset"] = json!(true);
        match case {
            "wrong_key" => next["session_key"] = json!("wrong"),
            "retired" => {
                db.execute("INSERT INTO state_meta VALUES(?,'true')",[format!("{}new-child",amateras_agent::persistence::sqlite::conversation::_store::retirement::RETIRED_PREFIX)]).unwrap();
            }
            "reused" => next["session_id"] = json!(parent),
            "empty" => next["session_id"] = json!(""),
            "queued" | "started" | "unknown" => admit(&db, parent, case, None),
            _ => {}
        }
        let store = SQLiteSessionBindingRepository::new(
            db,
            if case == "wrong_profile" {
                "else"
            } else {
                "work"
            }
            .into(),
        )
        .unwrap();
        let epoch = AuthorityEpoch::new(match case {
            "zero_epoch" => 0,
            "stale_epoch" => 3,
            _ => 4,
        });
        let id = SessionId::from(if case == "wrong_parent" {
            "absent"
        } else {
            parent
        });
        let result = store.reset_target(epoch, &id, next.as_object().unwrap());
        let ok = matches!(case, "normal" | "queued");
        assert_eq!(result.is_ok(), ok, "{result:?}");
        let binding = store.receipt(&SessionId::from(root().as_str())).unwrap();
        assert_eq!(
            binding.current_target().0,
            if ok { "new-child" } else { parent }
        );
        assert_eq!(binding.lineage.len(), n + 1 + usize::from(ok));
        assert_eq!(
            store.validate_lineage(&binding).unwrap(),
            binding.current_target()
        );
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(depth0_normal, 0, "normal");
    case!(depth0_wrong_profile, 0, "wrong_profile");
    case!(depth0_stale_epoch, 0, "stale_epoch");
    case!(depth0_zero_epoch, 0, "zero_epoch");
    case!(depth0_wrong_parent, 0, "wrong_parent");
    case!(depth0_wrong_key, 0, "wrong_key");
    case!(depth0_retired, 0, "retired");
    case!(depth0_reused, 0, "reused");
    case!(depth0_empty, 0, "empty");
    case!(depth0_queued, 0, "queued");
    case!(depth0_started, 0, "started");
    case!(depth0_unknown, 0, "unknown");
    case!(depth1_normal, 1, "normal");
    case!(depth1_wrong_profile, 1, "wrong_profile");
    case!(depth1_stale_epoch, 1, "stale_epoch");
    case!(depth1_zero_epoch, 1, "zero_epoch");
    case!(depth1_wrong_parent, 1, "wrong_parent");
    case!(depth1_wrong_key, 1, "wrong_key");
    case!(depth1_retired, 1, "retired");
    case!(depth1_reused, 1, "reused");
    case!(depth1_empty, 1, "empty");
    case!(depth1_queued, 1, "queued");
    case!(depth1_started, 1, "started");
    case!(depth1_unknown, 1, "unknown");
    case!(depth2_normal, 2, "normal");
    case!(depth2_wrong_profile, 2, "wrong_profile");
    case!(depth2_stale_epoch, 2, "stale_epoch");
    case!(depth2_zero_epoch, 2, "zero_epoch");
    case!(depth2_wrong_parent, 2, "wrong_parent");
    case!(depth2_wrong_key, 2, "wrong_key");
    case!(depth2_retired, 2, "retired");
    case!(depth2_reused, 2, "reused");
    case!(depth2_empty, 2, "empty");
    case!(depth2_queued, 2, "queued");
    case!(depth2_started, 2, "started");
    case!(depth2_unknown, 2, "unknown");
    case!(depth4_normal, 4, "normal");
    case!(depth4_wrong_profile, 4, "wrong_profile");
    case!(depth4_stale_epoch, 4, "stale_epoch");
    case!(depth4_zero_epoch, 4, "zero_epoch");
    case!(depth4_wrong_parent, 4, "wrong_parent");
    case!(depth4_wrong_key, 4, "wrong_key");
    case!(depth4_retired, 4, "retired");
    case!(depth4_reused, 4, "reused");
    case!(depth4_empty, 4, "empty");
    case!(depth4_queued, 4, "queued");
    case!(depth4_started, 4, "started");
    case!(depth4_unknown, 4, "unknown");
}
mod malformed {
    use super::*;
    fn check(n: usize, case: &str) {
        let mut db = chain(n);
        let mut v = saved(&db);
        let parent = v["entry"]["session_id"].as_str().unwrap().to_owned();
        match case {
            "routing" => db
                .execute_batch(
                    "UPDATE gateway_routing SET entry_json=json_object('session_id','moved')",
                )
                .unwrap(),
            "missing_route" => db.execute_batch("DELETE FROM gateway_routing").unwrap(),
            "malformed_route" => db
                .execute_batch("UPDATE gateway_routing SET entry_json='bad'")
                .unwrap(),
            "wrong_user" | "wrong_chat" | "wrong_route" | "compression" => {
                let field = match case {
                    "wrong_user" => "user_id",
                    "wrong_chat" => "chat_id",
                    "wrong_route" => "session_key",
                    _ => "end_reason",
                };
                db.execute(
                    &format!("UPDATE sessions SET {field}='compression' WHERE id=?"),
                    [&parent],
                )
                .unwrap();
            }
            "missing_policy" => db.execute_batch("DELETE FROM state_meta").unwrap(),
            "malformed_policy" => db
                .execute_batch("UPDATE state_meta SET value='bad'")
                .unwrap(),
            _ => {
                match case {
                    "policy_source" => v["policy"]["source"] = Value::Null,
                    "wrong_entry" => v["entry"]["session_id"] = json!("else"),
                    "missing_entry" => v["entry"] = Value::Null,
                    "wrong_lineage" => v["lineage"] = json!(["absent", parent]),
                    "repeated" => v["lineage"] = json!([root(), root()]),
                    "lineage_type" => v["lineage"] = json!("not-a-list"),
                    _ => v["principal_id"] = json!("someone-else"),
                }
                save(&db, &v);
            }
        }
        let result = issue(&mut db, 0);
        assert!(result.is_err(), "{result:?}");
        assert_eq!(count(&db, "SELECT count(*) FROM sessions"), n as i64 + 1);
        assert_eq!(
            count(
                &db,
                "SELECT sum(runtime_generation+runtime_revision) FROM sessions"
            ),
            0
        );
        assert_eq!(
            count(&db, "SELECT count(*) FROM conversation_generations"),
            0
        );
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(depth0_routing, 0, "routing");
    case!(depth0_missing_route, 0, "missing_route");
    case!(depth0_malformed_route, 0, "malformed_route");
    case!(depth0_wrong_user, 0, "wrong_user");
    case!(depth0_wrong_chat, 0, "wrong_chat");
    case!(depth0_wrong_route, 0, "wrong_route");
    case!(depth0_wrong_entry, 0, "wrong_entry");
    case!(depth0_missing_policy, 0, "missing_policy");
    case!(depth0_policy_source, 0, "policy_source");
    case!(depth0_malformed_policy, 0, "malformed_policy");
    case!(depth0_missing_entry, 0, "missing_entry");
    case!(depth0_wrong_lineage, 0, "wrong_lineage");
    case!(depth0_repeated, 0, "repeated");
    case!(depth0_lineage_type, 0, "lineage_type");
    case!(depth0_wrong_owner, 0, "wrong_owner");
    case!(depth0_compression, 0, "compression");
    case!(depth1_routing, 1, "routing");
    case!(depth1_missing_route, 1, "missing_route");
    case!(depth1_malformed_route, 1, "malformed_route");
    case!(depth1_wrong_user, 1, "wrong_user");
    case!(depth1_wrong_chat, 1, "wrong_chat");
    case!(depth1_wrong_route, 1, "wrong_route");
    case!(depth1_wrong_entry, 1, "wrong_entry");
    case!(depth1_missing_policy, 1, "missing_policy");
    case!(depth1_policy_source, 1, "policy_source");
    case!(depth1_malformed_policy, 1, "malformed_policy");
    case!(depth1_missing_entry, 1, "missing_entry");
    case!(depth1_wrong_lineage, 1, "wrong_lineage");
    case!(depth1_repeated, 1, "repeated");
    case!(depth1_lineage_type, 1, "lineage_type");
    case!(depth1_wrong_owner, 1, "wrong_owner");
    case!(depth1_compression, 1, "compression");
    case!(depth2_routing, 2, "routing");
    case!(depth2_missing_route, 2, "missing_route");
    case!(depth2_malformed_route, 2, "malformed_route");
    case!(depth2_wrong_user, 2, "wrong_user");
    case!(depth2_wrong_chat, 2, "wrong_chat");
    case!(depth2_wrong_route, 2, "wrong_route");
    case!(depth2_wrong_entry, 2, "wrong_entry");
    case!(depth2_missing_policy, 2, "missing_policy");
    case!(depth2_policy_source, 2, "policy_source");
    case!(depth2_malformed_policy, 2, "malformed_policy");
    case!(depth2_missing_entry, 2, "missing_entry");
    case!(depth2_wrong_lineage, 2, "wrong_lineage");
    case!(depth2_repeated, 2, "repeated");
    case!(depth2_lineage_type, 2, "lineage_type");
    case!(depth2_wrong_owner, 2, "wrong_owner");
    case!(depth2_compression, 2, "compression");
    case!(depth4_routing, 4, "routing");
    case!(depth4_missing_route, 4, "missing_route");
    case!(depth4_malformed_route, 4, "malformed_route");
    case!(depth4_wrong_user, 4, "wrong_user");
    case!(depth4_wrong_chat, 4, "wrong_chat");
    case!(depth4_wrong_route, 4, "wrong_route");
    case!(depth4_wrong_entry, 4, "wrong_entry");
    case!(depth4_missing_policy, 4, "missing_policy");
    case!(depth4_policy_source, 4, "policy_source");
    case!(depth4_malformed_policy, 4, "malformed_policy");
    case!(depth4_missing_entry, 4, "missing_entry");
    case!(depth4_wrong_lineage, 4, "wrong_lineage");
    case!(depth4_repeated, 4, "repeated");
    case!(depth4_lineage_type, 4, "lineage_type");
    case!(depth4_wrong_owner, 4, "wrong_owner");
    case!(depth4_compression, 4, "compression");
}
mod delayed {
    use super::*;
    fn check(n: usize, rounds: i64, kind: &str) {
        let mut db = chain(n);
        let mut prior = saved(&db)["entry"]["session_id"].clone();
        let mut receipts = vec![];
        for i in 0..rounds {
            let r = issue(&mut db, i).unwrap();
            assert_eq!(r["result"]["previous_target_session_id"], prior);
            prior = r["result"]["target_session_id"].clone();
            assert_eq!(r["result"]["revision"], i + 1);
            assert_eq!(r["result"]["execution_generation"], i + 1);
            assert_eq!(routed(&db), saved(&db)["entry"]);
            assert_eq!(saved(&db)["entry"]["session_id"], prior);
            assert_eq!(
                saved(&db)["lineage"].as_array().unwrap().len(),
                n + 2 + i as usize
            );
            receipts.push(r);
        }
        let before = saved(&db);
        for i in (0..rounds).rev() {
            let request = if kind == "new_request" {
                format!("new-{i}")
            } else {
                format!("reset-{i}")
            };
            let revision = if kind == "stale_revision" { rounds } else { i };
            let generation = if kind == "stale_generation" {
                rounds
            } else {
                i
            };
            let result = mutate_runtime_session(
                &mut db,
                4,
                "owner",
                &root(),
                &request,
                revision,
                &json!({"operation":"reset","payload":{}}),
                Some(generation),
            );
            if kind == "same" {
                let replay = result.unwrap();
                assert_eq!(replay["result"], receipts[i as usize]["result"]);
                assert_eq!(replay["replayed"], true)
            } else {
                assert_eq!(
                    result.unwrap_err().refusal_reason(),
                    Some(if kind == "new_request" {
                        "revision_conflict"
                    } else {
                        "admission_conflict"
                    })
                );
            }
        }
        assert_eq!(saved(&db), before);
        assert_eq!(conversation_generation(&db, "local", &route()).unwrap(), 1);
        assert_eq!(
            conversation_generation(&db, "acp", &route()).unwrap(),
            rounds - 1
        );
        assert_eq!(
            count(&db, "SELECT sum(runtime_revision) FROM sessions"),
            rounds
        );
        assert_eq!(
            count(&db, "SELECT sum(runtime_generation) FROM sessions"),
            rounds
        );
        assert_eq!(
            count(
                &db,
                "SELECT count(*) FROM sessions WHERE end_reason='session_reset'"
            ),
            rounds
        )
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(depth0_resets1_same, 0, 1, "same");
    case!(depth0_resets1_stale_generation, 0, 1, "stale_generation");
    case!(depth0_resets1_stale_revision, 0, 1, "stale_revision");
    case!(depth0_resets1_new_request, 0, 1, "new_request");
    case!(depth0_resets2_same, 0, 2, "same");
    case!(depth0_resets2_stale_generation, 0, 2, "stale_generation");
    case!(depth0_resets2_stale_revision, 0, 2, "stale_revision");
    case!(depth0_resets2_new_request, 0, 2, "new_request");
    case!(depth0_resets3_same, 0, 3, "same");
    case!(depth0_resets3_stale_generation, 0, 3, "stale_generation");
    case!(depth0_resets3_stale_revision, 0, 3, "stale_revision");
    case!(depth0_resets3_new_request, 0, 3, "new_request");
    case!(depth0_resets5_same, 0, 5, "same");
    case!(depth0_resets5_stale_generation, 0, 5, "stale_generation");
    case!(depth0_resets5_stale_revision, 0, 5, "stale_revision");
    case!(depth0_resets5_new_request, 0, 5, "new_request");
    case!(depth1_resets1_same, 1, 1, "same");
    case!(depth1_resets1_stale_generation, 1, 1, "stale_generation");
    case!(depth1_resets1_stale_revision, 1, 1, "stale_revision");
    case!(depth1_resets1_new_request, 1, 1, "new_request");
    case!(depth1_resets2_same, 1, 2, "same");
    case!(depth1_resets2_stale_generation, 1, 2, "stale_generation");
    case!(depth1_resets2_stale_revision, 1, 2, "stale_revision");
    case!(depth1_resets2_new_request, 1, 2, "new_request");
    case!(depth1_resets3_same, 1, 3, "same");
    case!(depth1_resets3_stale_generation, 1, 3, "stale_generation");
    case!(depth1_resets3_stale_revision, 1, 3, "stale_revision");
    case!(depth1_resets3_new_request, 1, 3, "new_request");
    case!(depth1_resets5_same, 1, 5, "same");
    case!(depth1_resets5_stale_generation, 1, 5, "stale_generation");
    case!(depth1_resets5_stale_revision, 1, 5, "stale_revision");
    case!(depth1_resets5_new_request, 1, 5, "new_request");
    case!(depth2_resets1_same, 2, 1, "same");
    case!(depth2_resets1_stale_generation, 2, 1, "stale_generation");
    case!(depth2_resets1_stale_revision, 2, 1, "stale_revision");
    case!(depth2_resets1_new_request, 2, 1, "new_request");
    case!(depth2_resets2_same, 2, 2, "same");
    case!(depth2_resets2_stale_generation, 2, 2, "stale_generation");
    case!(depth2_resets2_stale_revision, 2, 2, "stale_revision");
    case!(depth2_resets2_new_request, 2, 2, "new_request");
    case!(depth2_resets3_same, 2, 3, "same");
    case!(depth2_resets3_stale_generation, 2, 3, "stale_generation");
    case!(depth2_resets3_stale_revision, 2, 3, "stale_revision");
    case!(depth2_resets3_new_request, 2, 3, "new_request");
    case!(depth2_resets5_same, 2, 5, "same");
    case!(depth2_resets5_stale_generation, 2, 5, "stale_generation");
    case!(depth2_resets5_stale_revision, 2, 5, "stale_revision");
    case!(depth2_resets5_new_request, 2, 5, "new_request");
    case!(depth4_resets1_same, 4, 1, "same");
    case!(depth4_resets1_stale_generation, 4, 1, "stale_generation");
    case!(depth4_resets1_stale_revision, 4, 1, "stale_revision");
    case!(depth4_resets1_new_request, 4, 1, "new_request");
    case!(depth4_resets2_same, 4, 2, "same");
    case!(depth4_resets2_stale_generation, 4, 2, "stale_generation");
    case!(depth4_resets2_stale_revision, 4, 2, "stale_revision");
    case!(depth4_resets2_new_request, 4, 2, "new_request");
    case!(depth4_resets3_same, 4, 3, "same");
    case!(depth4_resets3_stale_generation, 4, 3, "stale_generation");
    case!(depth4_resets3_stale_revision, 4, 3, "stale_revision");
    case!(depth4_resets3_new_request, 4, 3, "new_request");
    case!(depth4_resets5_same, 4, 5, "same");
    case!(depth4_resets5_stale_generation, 4, 5, "stale_generation");
    case!(depth4_resets5_stale_revision, 4, 5, "stale_revision");
    case!(depth4_resets5_new_request, 4, 5, "new_request");
}

#[test]
fn generation_survives_pruning_and_schema_reopen() {
    let mut db = ready();
    db.execute(
        "INSERT INTO conversation_generations VALUES('local',?,12)",
        [route()],
    )
    .unwrap();
    ensure_binding_schema(&db).unwrap();
    ensure_runtime_schema(&db).unwrap();
    issue(&mut db, 0).unwrap();
    assert_eq!(
        conversation_generation(&db, " local ", &route()).unwrap(),
        13
    );
    assert_eq!(conversation_generation(&db, "local", "other").unwrap(), 0);
    assert_eq!(conversation_generation(&db, "other", &route()).unwrap(), 0);
    db.execute_batch("DELETE FROM messages; DELETE FROM sessions")
        .unwrap();
    assert_eq!(conversation_generation(&db, "local", &route()).unwrap(), 13);
}
