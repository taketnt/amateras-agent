#[path = "transfer/branches.rs"]
pub mod fixture;
use fixture::*;
#[path = "transfer/branch_client.rs"]
pub mod client;
#[path = "transfer/imports.rs"]
pub mod imports;
use imports::*;
mod external {
    use super::*;
    fn check(kind: &str, position: &str, tree: &str) {
        let (db, repo) = open();
        let mut h = Receiver::default();
        if kind != "missing" {
            send(&repo,&mut h,&request("old",json!([{"id":"old","title":"original","messages":[{"role":"user","content":"safe"}]}]))).unwrap();
            let key = format!("{BINDING_PREFIX}old");
            match kind {
                "profile" => {
                    db.execute("UPDATE sessions SET profile_name='elsewhere'", [])
                        .unwrap();
                }
                "unbound" => {
                    db.execute("DELETE FROM state_meta WHERE key=?", [key])
                        .unwrap();
                }
                "other" | "broken" | "retired_label" => {
                    let saved = match kind {
                        "broken" => "broken".into(),
                        "other" => json!(["work", "someone"]).to_string(),
                        _ => json!(["work", "former"]).to_string(),
                    };
                    db.execute(
                        "UPDATE state_meta SET value=? WHERE key=?",
                        params![saved, key],
                    )
                    .unwrap();
                }
                _ => {}
            }
        }
        let saved = history_binding(&db, "old").unwrap();
        let mut batch = vec![json!({"id":"new","parent_session_id":"old"})];
        if tree != "simple" {
            batch.push(
                json!({"id":"next","parent_session_id":if tree=="siblings"{"old"}else{"new"}}),
            )
        }
        if tree == "grandchild" {
            batch.push(json!({"id":"end","parent_session_id":"next"}))
        }
        let donor = json!({"id":"old","title":"replace","runtime_generation":99,"parent_session_id":"missing-parent"});
        if position == "skipped" {
            batch.push(donor)
        } else if position == "anchor" {
            batch.insert(0, donor)
        }
        let first = if position == "anchor" { "old" } else { "new" };
        let mut p = request(first, json!(batch));
        p["request_id"] = json!("different");
        if first == "old" && kind != "missing" {
            p["expected_revision"] = json!(1);
            p["expected_generation"] = json!(0)
        }
        let result = send(&repo, &mut h, &p).unwrap();
        let fresh = kind == "missing" && position != "omitted";
        let allowed = kind == "own" || fresh;
        assert_eq!(
            result["skipped"],
            usize::from(position != "omitted" && !fresh)
        );
        assert_eq!(result["revision"], 1);
        assert_eq!(
            get(&db, "new", "parent_session_id").as_deref(),
            if allowed { Some("old") } else { None }
        );
        if tree != "simple" {
            assert_eq!(
                get(&db, "next", "parent_session_id").as_deref(),
                if tree == "siblings" {
                    allowed.then_some("old")
                } else {
                    Some("new")
                }
            )
        }
        if tree == "grandchild" {
            assert_eq!(
                get(&db, "end", "parent_session_id").as_deref(),
                Some("next")
            )
        }
        if kind != "missing" {
            assert_eq!(get(&db, "old", "title").unwrap(), "original");
            assert_eq!(rows(&db, "old")[0]["content"], "safe");
            assert_eq!(history_binding(&db, "old").unwrap(), saved);
            assert_eq!(get(&db, "old", "runtime_revision").unwrap(), "1")
        }
        assert_eq!(send(&repo, &mut h, &p).unwrap(), result)
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(own_omitted_simple, "own", "omitted", "simple");
    case!(own_omitted_child, "own", "omitted", "child");
    case!(own_omitted_grandchild, "own", "omitted", "grandchild");
    case!(own_omitted_siblings, "own", "omitted", "siblings");
    case!(own_skipped_simple, "own", "skipped", "simple");
    case!(own_skipped_child, "own", "skipped", "child");
    case!(own_skipped_grandchild, "own", "skipped", "grandchild");
    case!(own_skipped_siblings, "own", "skipped", "siblings");
    case!(own_anchor_simple, "own", "anchor", "simple");
    case!(own_anchor_child, "own", "anchor", "child");
    case!(own_anchor_grandchild, "own", "anchor", "grandchild");
    case!(own_anchor_siblings, "own", "anchor", "siblings");
    case!(other_omitted_simple, "other", "omitted", "simple");
    case!(other_omitted_child, "other", "omitted", "child");
    case!(other_omitted_grandchild, "other", "omitted", "grandchild");
    case!(other_omitted_siblings, "other", "omitted", "siblings");
    case!(other_skipped_simple, "other", "skipped", "simple");
    case!(other_skipped_child, "other", "skipped", "child");
    case!(other_skipped_grandchild, "other", "skipped", "grandchild");
    case!(other_skipped_siblings, "other", "skipped", "siblings");
    case!(other_anchor_simple, "other", "anchor", "simple");
    case!(other_anchor_child, "other", "anchor", "child");
    case!(other_anchor_grandchild, "other", "anchor", "grandchild");
    case!(other_anchor_siblings, "other", "anchor", "siblings");
    case!(unbound_omitted_simple, "unbound", "omitted", "simple");
    case!(unbound_omitted_child, "unbound", "omitted", "child");
    case!(
        unbound_omitted_grandchild,
        "unbound",
        "omitted",
        "grandchild"
    );
    case!(unbound_omitted_siblings, "unbound", "omitted", "siblings");
    case!(unbound_skipped_simple, "unbound", "skipped", "simple");
    case!(unbound_skipped_child, "unbound", "skipped", "child");
    case!(
        unbound_skipped_grandchild,
        "unbound",
        "skipped",
        "grandchild"
    );
    case!(unbound_skipped_siblings, "unbound", "skipped", "siblings");
    case!(unbound_anchor_simple, "unbound", "anchor", "simple");
    case!(unbound_anchor_child, "unbound", "anchor", "child");
    case!(unbound_anchor_grandchild, "unbound", "anchor", "grandchild");
    case!(unbound_anchor_siblings, "unbound", "anchor", "siblings");
    case!(broken_omitted_simple, "broken", "omitted", "simple");
    case!(broken_omitted_child, "broken", "omitted", "child");
    case!(broken_omitted_grandchild, "broken", "omitted", "grandchild");
    case!(broken_omitted_siblings, "broken", "omitted", "siblings");
    case!(broken_skipped_simple, "broken", "skipped", "simple");
    case!(broken_skipped_child, "broken", "skipped", "child");
    case!(broken_skipped_grandchild, "broken", "skipped", "grandchild");
    case!(broken_skipped_siblings, "broken", "skipped", "siblings");
    case!(broken_anchor_simple, "broken", "anchor", "simple");
    case!(broken_anchor_child, "broken", "anchor", "child");
    case!(broken_anchor_grandchild, "broken", "anchor", "grandchild");
    case!(broken_anchor_siblings, "broken", "anchor", "siblings");
    case!(missing_omitted_simple, "missing", "omitted", "simple");
    case!(missing_omitted_child, "missing", "omitted", "child");
    case!(
        missing_omitted_grandchild,
        "missing",
        "omitted",
        "grandchild"
    );
    case!(missing_omitted_siblings, "missing", "omitted", "siblings");
    case!(missing_skipped_simple, "missing", "skipped", "simple");
    case!(missing_skipped_child, "missing", "skipped", "child");
    case!(
        missing_skipped_grandchild,
        "missing",
        "skipped",
        "grandchild"
    );
    case!(missing_skipped_siblings, "missing", "skipped", "siblings");
    case!(missing_anchor_simple, "missing", "anchor", "simple");
    case!(missing_anchor_child, "missing", "anchor", "child");
    case!(missing_anchor_grandchild, "missing", "anchor", "grandchild");
    case!(missing_anchor_siblings, "missing", "anchor", "siblings");
    case!(profile_omitted_simple, "profile", "omitted", "simple");
    case!(profile_omitted_child, "profile", "omitted", "child");
    case!(
        profile_omitted_grandchild,
        "profile",
        "omitted",
        "grandchild"
    );
    case!(profile_omitted_siblings, "profile", "omitted", "siblings");
    case!(profile_skipped_simple, "profile", "skipped", "simple");
    case!(profile_skipped_child, "profile", "skipped", "child");
    case!(
        profile_skipped_grandchild,
        "profile",
        "skipped",
        "grandchild"
    );
    case!(profile_skipped_siblings, "profile", "skipped", "siblings");
    case!(profile_anchor_simple, "profile", "anchor", "simple");
    case!(profile_anchor_child, "profile", "anchor", "child");
    case!(profile_anchor_grandchild, "profile", "anchor", "grandchild");
    case!(profile_anchor_siblings, "profile", "anchor", "siblings");
    case!(
        retired_label_omitted_simple,
        "retired_label",
        "omitted",
        "simple"
    );
    case!(
        retired_label_omitted_child,
        "retired_label",
        "omitted",
        "child"
    );
    case!(
        retired_label_omitted_grandchild,
        "retired_label",
        "omitted",
        "grandchild"
    );
    case!(
        retired_label_omitted_siblings,
        "retired_label",
        "omitted",
        "siblings"
    );
    case!(
        retired_label_skipped_simple,
        "retired_label",
        "skipped",
        "simple"
    );
    case!(
        retired_label_skipped_child,
        "retired_label",
        "skipped",
        "child"
    );
    case!(
        retired_label_skipped_grandchild,
        "retired_label",
        "skipped",
        "grandchild"
    );
    case!(
        retired_label_skipped_siblings,
        "retired_label",
        "skipped",
        "siblings"
    );
    case!(
        retired_label_anchor_simple,
        "retired_label",
        "anchor",
        "simple"
    );
    case!(
        retired_label_anchor_child,
        "retired_label",
        "anchor",
        "child"
    );
    case!(
        retired_label_anchor_grandchild,
        "retired_label",
        "anchor",
        "grandchild"
    );
    case!(
        retired_label_anchor_siblings,
        "retired_label",
        "anchor",
        "siblings"
    );
}
mod graph {
    use super::*;
    fn check(kind: &str, order: &str, content: &str) {
        let (db, repo) = open();
        let mut h = Receiver::default();
        let mut links = match kind {
            "chain" => ["b", "c", ""],
            "cycle" => ["b", "c", "a"],
            "pair" => ["b", "a", "a"],
            "self_link" => ["a", "b", "c"],
            "fork" => ["", "a", "a"],
            _ => ["missing", "a", "b"],
        };
        let keys = order
            .chars()
            .map(|c| (c as u8 - b'a') as usize)
            .collect::<Vec<_>>();
        let ids = ["a", "b", "c"];
        let batch=keys.iter().map(|&i|json!({"id":ids[i],"parent_session_id":links[i],"messages":if content=="empty"{json!([])}else{json!([{"role":"user","content":ids[i]}])}})).collect::<Vec<_>>();
        let p = request(ids[keys[0]], json!(batch));
        let r = send(&repo, &mut h, &p).unwrap();
        assert_eq!(
            r["imported_ids"],
            json!(keys.iter().map(|&i| ids[i]).collect::<Vec<_>>())
        );
        let lost = match kind {
            "chain" | "fork" => 0,
            "self_link" => {
                links = ["", "", ""];
                3
            }
            "cycle" => {
                links[keys[0]] = "";
                1
            }
            "pair" => {
                links[*keys.iter().find(|&&k| k != 2).unwrap()] = "";
                if keys[0] == 2 {
                    links[2] = "";
                    2
                } else {
                    1
                }
            }
            _ => {
                links[0] = "";
                1
            }
        };
        assert_eq!(r["detached"], lost, "{r}");
        for (&id, &link) in ids.iter().zip(&links) {
            assert_eq!(
                get(&db, id, "parent_session_id").as_deref(),
                (!link.is_empty()).then_some(link)
            );
            assert_eq!(get(&db, id, "runtime_revision").unwrap(), "1");
            if content == "populated" {
                assert_eq!(rows(&db, id)[0]["content"], id)
            }
        }
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(chain_abc_empty, "chain", "abc", "empty");
    case!(chain_abc_populated, "chain", "abc", "populated");
    case!(chain_acb_empty, "chain", "acb", "empty");
    case!(chain_acb_populated, "chain", "acb", "populated");
    case!(chain_bac_empty, "chain", "bac", "empty");
    case!(chain_bac_populated, "chain", "bac", "populated");
    case!(chain_bca_empty, "chain", "bca", "empty");
    case!(chain_bca_populated, "chain", "bca", "populated");
    case!(chain_cab_empty, "chain", "cab", "empty");
    case!(chain_cab_populated, "chain", "cab", "populated");
    case!(chain_cba_empty, "chain", "cba", "empty");
    case!(chain_cba_populated, "chain", "cba", "populated");
    case!(cycle_abc_empty, "cycle", "abc", "empty");
    case!(cycle_abc_populated, "cycle", "abc", "populated");
    case!(cycle_acb_empty, "cycle", "acb", "empty");
    case!(cycle_acb_populated, "cycle", "acb", "populated");
    case!(cycle_bac_empty, "cycle", "bac", "empty");
    case!(cycle_bac_populated, "cycle", "bac", "populated");
    case!(cycle_bca_empty, "cycle", "bca", "empty");
    case!(cycle_bca_populated, "cycle", "bca", "populated");
    case!(cycle_cab_empty, "cycle", "cab", "empty");
    case!(cycle_cab_populated, "cycle", "cab", "populated");
    case!(cycle_cba_empty, "cycle", "cba", "empty");
    case!(cycle_cba_populated, "cycle", "cba", "populated");
    case!(pair_abc_empty, "pair", "abc", "empty");
    case!(pair_abc_populated, "pair", "abc", "populated");
    case!(pair_acb_empty, "pair", "acb", "empty");
    case!(pair_acb_populated, "pair", "acb", "populated");
    case!(pair_bac_empty, "pair", "bac", "empty");
    case!(pair_bac_populated, "pair", "bac", "populated");
    case!(pair_bca_empty, "pair", "bca", "empty");
    case!(pair_bca_populated, "pair", "bca", "populated");
    case!(pair_cab_empty, "pair", "cab", "empty");
    case!(pair_cab_populated, "pair", "cab", "populated");
    case!(pair_cba_empty, "pair", "cba", "empty");
    case!(pair_cba_populated, "pair", "cba", "populated");
    case!(self_link_abc_empty, "self_link", "abc", "empty");
    case!(self_link_abc_populated, "self_link", "abc", "populated");
    case!(self_link_acb_empty, "self_link", "acb", "empty");
    case!(self_link_acb_populated, "self_link", "acb", "populated");
    case!(self_link_bac_empty, "self_link", "bac", "empty");
    case!(self_link_bac_populated, "self_link", "bac", "populated");
    case!(self_link_bca_empty, "self_link", "bca", "empty");
    case!(self_link_bca_populated, "self_link", "bca", "populated");
    case!(self_link_cab_empty, "self_link", "cab", "empty");
    case!(self_link_cab_populated, "self_link", "cab", "populated");
    case!(self_link_cba_empty, "self_link", "cba", "empty");
    case!(self_link_cba_populated, "self_link", "cba", "populated");
    case!(fork_abc_empty, "fork", "abc", "empty");
    case!(fork_abc_populated, "fork", "abc", "populated");
    case!(fork_acb_empty, "fork", "acb", "empty");
    case!(fork_acb_populated, "fork", "acb", "populated");
    case!(fork_bac_empty, "fork", "bac", "empty");
    case!(fork_bac_populated, "fork", "bac", "populated");
    case!(fork_bca_empty, "fork", "bca", "empty");
    case!(fork_bca_populated, "fork", "bca", "populated");
    case!(fork_cab_empty, "fork", "cab", "empty");
    case!(fork_cab_populated, "fork", "cab", "populated");
    case!(fork_cba_empty, "fork", "cba", "empty");
    case!(fork_cba_populated, "fork", "cba", "populated");
    case!(missing_abc_empty, "missing", "abc", "empty");
    case!(missing_abc_populated, "missing", "abc", "populated");
    case!(missing_acb_empty, "missing", "acb", "empty");
    case!(missing_acb_populated, "missing", "acb", "populated");
    case!(missing_bac_empty, "missing", "bac", "empty");
    case!(missing_bac_populated, "missing", "bac", "populated");
    case!(missing_bca_empty, "missing", "bca", "empty");
    case!(missing_bca_populated, "missing", "bca", "populated");
    case!(missing_cab_empty, "missing", "cab", "empty");
    case!(missing_cab_populated, "missing", "cab", "populated");
    case!(missing_cba_empty, "missing", "cba", "empty");
    case!(missing_cba_populated, "missing", "cba", "populated");
}
mod fences {
    use super::*;
    fn check(kind: &str, shape: &str, flag: &str) {
        let (db, repo) = open();
        let mut h = Receiver::default();
        let p = request("a", json!([{"id":"a","archived":flag=="archived"}]));
        let original = send(&repo, &mut h, &p).unwrap();
        db.execute(
            "UPDATE sessions SET runtime_revision=7,runtime_generation=3",
            [],
        )
        .unwrap();
        let mut q = request(
            "a",
            match shape {
                "mixed" => json!([{"id":"a"},{"id":"b"}]),
                "reversed" => json!([{"id":"a"},{"id":"c"},{"id":"b"}]),
                _ => json!([{"id":"a"}]),
            },
        );
        q["request_id"] = json!("second");
        q["expected_revision"] = json!(7);
        q["expected_generation"] = json!(3);
        let reason = match kind {
            "bad_revision" => {
                q["expected_revision"] = json!(6);
                "revision_conflict"
            }
            "future" => {
                q["expected_revision"] = json!(8);
                "revision_conflict"
            }
            "stale" => {
                q["expected_generation"] = json!(4);
                "stale_generation"
            }
            "missing" => {
                q["expected_generation"] = Value::Null;
                ""
            }
            "changed_epoch" => {
                db.execute("UPDATE runtime_epoch SET epoch=8", []).unwrap();
                q = p;
                "stale_epoch"
            }
            "retry" => {
                q = p;
                ""
            }
            "new_request" => {
                q["request_id"] = json!("bring");
                "admission_conflict"
            }
            _ => "",
        };
        let result = send(&repo, &mut h, &q);
        if !reason.is_empty() {
            assert_eq!(result.unwrap_err().reason, reason);
            assert_eq!(count(&db, "sessions"), 1)
        } else if kind == "retry" {
            assert_eq!(result.unwrap(), original);
            assert_eq!(h.events.len(), 1)
        } else {
            let r = result.unwrap();
            assert_eq!(r["revision"], 7);
            assert_eq!(r["execution_generation"], 3);
            assert_eq!(r["skipped_ids"], json!(["a"]));
            assert_eq!(
                r["imported_ids"],
                match shape {
                    "mixed" => json!(["b"]),
                    "reversed" => json!(["c", "b"]),
                    _ => json!([]),
                }
            )
        }
        assert_eq!(get(&db, "a", "runtime_revision").unwrap(), "7");
        assert_eq!(
            get(&db, "a", "archived").unwrap(),
            if flag == "archived" { "1" } else { "0" }
        )
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(bad_revision_old_plain, "bad_revision", "old", "plain");
    case!(bad_revision_old_archived, "bad_revision", "old", "archived");
    case!(bad_revision_mixed_plain, "bad_revision", "mixed", "plain");
    case!(
        bad_revision_mixed_archived,
        "bad_revision",
        "mixed",
        "archived"
    );
    case!(
        bad_revision_reversed_plain,
        "bad_revision",
        "reversed",
        "plain"
    );
    case!(
        bad_revision_reversed_archived,
        "bad_revision",
        "reversed",
        "archived"
    );
    case!(stale_old_plain, "stale", "old", "plain");
    case!(stale_old_archived, "stale", "old", "archived");
    case!(stale_mixed_plain, "stale", "mixed", "plain");
    case!(stale_mixed_archived, "stale", "mixed", "archived");
    case!(stale_reversed_plain, "stale", "reversed", "plain");
    case!(stale_reversed_archived, "stale", "reversed", "archived");
    case!(good_old_plain, "good", "old", "plain");
    case!(good_old_archived, "good", "old", "archived");
    case!(good_mixed_plain, "good", "mixed", "plain");
    case!(good_mixed_archived, "good", "mixed", "archived");
    case!(good_reversed_plain, "good", "reversed", "plain");
    case!(good_reversed_archived, "good", "reversed", "archived");
    case!(missing_old_plain, "missing", "old", "plain");
    case!(missing_old_archived, "missing", "old", "archived");
    case!(missing_mixed_plain, "missing", "mixed", "plain");
    case!(missing_mixed_archived, "missing", "mixed", "archived");
    case!(missing_reversed_plain, "missing", "reversed", "plain");
    case!(missing_reversed_archived, "missing", "reversed", "archived");
    case!(changed_epoch_old_plain, "changed_epoch", "old", "plain");
    case!(
        changed_epoch_old_archived,
        "changed_epoch",
        "old",
        "archived"
    );
    case!(changed_epoch_mixed_plain, "changed_epoch", "mixed", "plain");
    case!(
        changed_epoch_mixed_archived,
        "changed_epoch",
        "mixed",
        "archived"
    );
    case!(
        changed_epoch_reversed_plain,
        "changed_epoch",
        "reversed",
        "plain"
    );
    case!(
        changed_epoch_reversed_archived,
        "changed_epoch",
        "reversed",
        "archived"
    );
    case!(new_request_old_plain, "new_request", "old", "plain");
    case!(new_request_old_archived, "new_request", "old", "archived");
    case!(new_request_mixed_plain, "new_request", "mixed", "plain");
    case!(
        new_request_mixed_archived,
        "new_request",
        "mixed",
        "archived"
    );
    case!(
        new_request_reversed_plain,
        "new_request",
        "reversed",
        "plain"
    );
    case!(
        new_request_reversed_archived,
        "new_request",
        "reversed",
        "archived"
    );
    case!(retry_old_plain, "retry", "old", "plain");
    case!(retry_old_archived, "retry", "old", "archived");
    case!(retry_mixed_plain, "retry", "mixed", "plain");
    case!(retry_mixed_archived, "retry", "mixed", "archived");
    case!(retry_reversed_plain, "retry", "reversed", "plain");
    case!(retry_reversed_archived, "retry", "reversed", "archived");
    case!(future_old_plain, "future", "old", "plain");
    case!(future_old_archived, "future", "old", "archived");
    case!(future_mixed_plain, "future", "mixed", "plain");
    case!(future_mixed_archived, "future", "mixed", "archived");
    case!(future_reversed_plain, "future", "reversed", "plain");
    case!(future_reversed_archived, "future", "reversed", "archived");
}

#[test]
fn maximum_count_and_one_over() {
    let (db, repo) = open();
    let mut h = Receiver::default();
    let mut data = (0..=500)
        .map(|i| json!({"id":format!("s{i}")}))
        .collect::<Vec<_>>();
    assert_eq!(
        send(&repo, &mut h, &request("s0", json!(data)))
            .unwrap_err()
            .reason,
        "invalid_params"
    );
    empty(&db);
    assert!(h.checks.borrow().is_empty());
    data.pop();
    let result = send(&repo, &mut h, &request("s0", json!(data))).unwrap();
    assert_eq!(result["imported"], 500);
    assert_eq!(count(&db, "sessions"), 500);
    assert_eq!(result["imported_ids"][499], "s499");
}
#[test]
fn scoped_history_cannot_authorize_a_route() {
    let (db, repo) = open();
    let mut h = Receiver::default();
    let p = request(
        "a",
        json!([{"id":"a","session_key":"route","origin_json":"{}","user_id":"foreign","chat_id":"external","messages":[{"role":"user","content":"ok"}]}]),
    );
    send(&repo, &mut h, &p).unwrap();
    use amateras_agent::persistence::sqlite::authority::_binding_history::authorize_history;
    assert!(authorize_history(&db, "a", "work", "owner", false, None, None).unwrap());
    assert!(authorize_history(&db, "a", "work", "foreign", true, None, None).is_err());
}
