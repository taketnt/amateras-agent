#[path = "transfer/branches.rs"]
pub mod fixture;
use fixture::*;
#[path = "transfer/branch_client.rs"]
pub mod client;
use client::*;

use amateras_agent::{
    gateway::session_mutations::{history_session, HistoryOwner},
    persistence::authority::runtime::{MutationOutcome, COMPACTED_TARGET_DETAIL},
    tui_gateway::method_ctx::WithHistory,
};
impl HistoryOwner for Host {
    fn authorize_history(&self, a: &AuthorityConnection, s: &str, _: &str) -> ControlResult<()> {
        self.authorize_branch(a, s)
    }
    fn active_project(&self, id: &str) -> bool {
        self.selected.set(self.selected.get() + 1);
        id == "active" && self.fail.is_none()
    }
    fn history_committed(&mut self, s: &str, outcome: &MutationOutcome) {
        assert_eq!(s, root());
        assert!(!outcome.replayed);
        self.events.push(Value::Object(outcome.result.clone()));
        if let Some(gone) = &outcome.gone {
            assert_eq!(gone.session_ids, [root()]);
            assert_eq!(gone.reason, "archive");
            self.connected.push(1)
        }
    }
}
fn request(op: &str) -> Value {
    let mut p = params(match op {
        "rename" => json!({"title":"新規"}),
        "voice" => json!({"title":"音声","voice_chat":true}),
        "archive" => json!({"archived":true}),
        "sidebar" => json!({"pinned":true,"unread":true}),
        "project" => json!({"project_membership":{"state":"assigned","project_id":"active"}}),
        _ => json!({"target_message_id":1}),
    });
    p["operation"] = json!(match op {
        "voice" => "rename",
        "project" => "sidebar",
        _ => op,
    });
    p
}
fn prepared_db() -> Connection {
    let db = database();
    append(&db, &root(), json!({"role":"user","content":"first"}));
    db.execute_batch("UPDATE sessions SET row_count=1").unwrap();
    db
}
mod transport {
    use super::*;
    fn check(op: &str, case: &str) {
        let db = store(prepared_db());
        let mut host = Host::default();
        let mut t = link();
        let mut h = WithHistory {
            runtime: &db,
            host: &mut host,
            profile: "work",
            epoch: 4,
        };
        let r = rpc(
            &mut t,
            &mut h,
            "session.resume",
            json!({"session_id":root()}),
        );
        assert!(r.get("result").is_some(), "{r}");
        let mut p = request(op);
        match case {
            "stale" => p["expected_revision"] = json!(2),
            "missing" => p["request_id"] = json!(""),
            "permission" => h.host.deny_at = Some(1),
            "revoked" => h.host.deny_at = Some(2),
            "extra" => p["unexpected"] = json!(1),
            "generation" => p["expected_generation"] = json!(3),
            _ => {}
        }
        let r = rpc(&mut t, &mut h, "session.mutate", p.clone());
        if matches!(case, "success" | "retry" | "collision") {
            assert_eq!(r["result"]["revision"], 1, "{r}");
            assert_eq!(r["result"]["operation"], p["operation"]);
            assert_eq!(h.host.events, [r["result"].clone()]);
            assert_eq!(h.host.connected.len(), usize::from(op == "archive"));
            if case != "success" {
                h.host.fail = Some("closed");
                if case == "collision" {
                    p["expected_revision"] = json!(1)
                }
                let again = rpc(&mut t, &mut h, "session.mutate", p);
                if case == "retry" {
                    assert_eq!(again, r)
                } else {
                    assert!(again.get("error").is_some(), "{again}")
                }
                assert_eq!(h.host.events.len(), 1);
                assert_eq!(h.host.selected.get(), usize::from(op == "project"));
            }
        } else {
            assert!(r.get("error").is_some(), "{r}");
            assert!(h.host.events.is_empty())
        }
    }
    #[test]
    fn transport_rename_success() {
        check("rename", "success")
    }
    #[test]
    fn transport_rename_retry() {
        check("rename", "retry")
    }
    #[test]
    fn transport_rename_stale() {
        check("rename", "stale")
    }
    #[test]
    fn transport_rename_missing() {
        check("rename", "missing")
    }
    #[test]
    fn transport_rename_permission() {
        check("rename", "permission")
    }
    #[test]
    fn transport_rename_revoked() {
        check("rename", "revoked")
    }
    #[test]
    fn transport_rename_collision() {
        check("rename", "collision")
    }
    #[test]
    fn transport_rename_extra() {
        check("rename", "extra")
    }
    #[test]
    fn transport_rename_generation() {
        check("rename", "generation")
    }
    #[test]
    fn transport_voice_success() {
        check("voice", "success")
    }
    #[test]
    fn transport_voice_retry() {
        check("voice", "retry")
    }
    #[test]
    fn transport_voice_stale() {
        check("voice", "stale")
    }
    #[test]
    fn transport_voice_missing() {
        check("voice", "missing")
    }
    #[test]
    fn transport_voice_permission() {
        check("voice", "permission")
    }
    #[test]
    fn transport_voice_revoked() {
        check("voice", "revoked")
    }
    #[test]
    fn transport_voice_collision() {
        check("voice", "collision")
    }
    #[test]
    fn transport_voice_extra() {
        check("voice", "extra")
    }
    #[test]
    fn transport_voice_generation() {
        check("voice", "generation")
    }
    #[test]
    fn transport_archive_success() {
        check("archive", "success")
    }
    #[test]
    fn transport_archive_retry() {
        check("archive", "retry")
    }
    #[test]
    fn transport_archive_stale() {
        check("archive", "stale")
    }
    #[test]
    fn transport_archive_missing() {
        check("archive", "missing")
    }
    #[test]
    fn transport_archive_permission() {
        check("archive", "permission")
    }
    #[test]
    fn transport_archive_revoked() {
        check("archive", "revoked")
    }
    #[test]
    fn transport_archive_collision() {
        check("archive", "collision")
    }
    #[test]
    fn transport_archive_extra() {
        check("archive", "extra")
    }
    #[test]
    fn transport_archive_generation() {
        check("archive", "generation")
    }
    #[test]
    fn transport_sidebar_success() {
        check("sidebar", "success")
    }
    #[test]
    fn transport_sidebar_retry() {
        check("sidebar", "retry")
    }
    #[test]
    fn transport_sidebar_stale() {
        check("sidebar", "stale")
    }
    #[test]
    fn transport_sidebar_missing() {
        check("sidebar", "missing")
    }
    #[test]
    fn transport_sidebar_permission() {
        check("sidebar", "permission")
    }
    #[test]
    fn transport_sidebar_revoked() {
        check("sidebar", "revoked")
    }
    #[test]
    fn transport_sidebar_collision() {
        check("sidebar", "collision")
    }
    #[test]
    fn transport_sidebar_extra() {
        check("sidebar", "extra")
    }
    #[test]
    fn transport_sidebar_generation() {
        check("sidebar", "generation")
    }
    #[test]
    fn transport_rewind_success() {
        check("rewind", "success")
    }
    #[test]
    fn transport_rewind_retry() {
        check("rewind", "retry")
    }
    #[test]
    fn transport_rewind_stale() {
        check("rewind", "stale")
    }
    #[test]
    fn transport_rewind_missing() {
        check("rewind", "missing")
    }
    #[test]
    fn transport_rewind_permission() {
        check("rewind", "permission")
    }
    #[test]
    fn transport_rewind_revoked() {
        check("rewind", "revoked")
    }
    #[test]
    fn transport_rewind_collision() {
        check("rewind", "collision")
    }
    #[test]
    fn transport_rewind_extra() {
        check("rewind", "extra")
    }
    #[test]
    fn transport_rewind_generation() {
        check("rewind", "generation")
    }
    #[test]
    fn transport_project_success() {
        check("project", "success")
    }
    #[test]
    fn transport_project_retry() {
        check("project", "retry")
    }
    #[test]
    fn transport_project_stale() {
        check("project", "stale")
    }
    #[test]
    fn transport_project_missing() {
        check("project", "missing")
    }
    #[test]
    fn transport_project_permission() {
        check("project", "permission")
    }
    #[test]
    fn transport_project_revoked() {
        check("project", "revoked")
    }
    #[test]
    fn transport_project_collision() {
        check("project", "collision")
    }
    #[test]
    fn transport_project_extra() {
        check("project", "extra")
    }
    #[test]
    fn transport_project_generation() {
        check("project", "generation")
    }
}
mod guards {
    use super::*;
    fn check(op: &str, case: &str) {
        let db = store(prepared_db());
        let mut host = Host::default();
        let mut p = request(op);
        let a = match case {
            "read" => actor(&["read"]),
            "control" => actor(&["control"]),
            "neither" => actor(&[]),
            _ => actor(&["control", "read"]),
        };
        match case {
            "wrong_session" => p["session_id"] = json!("other"),
            "malformed" => p["payload"] = json!({"unknown":true}),
            "first" => host.deny_at = Some(1),
            "second" => host.deny_at = Some(2),
            _ => {}
        }
        let result = history_session(
            &db,
            if case == "epoch" { 3 } else { 4 },
            if case == "profile" { "else" } else { "work" },
            &a,
            &p,
            &mut host,
        );
        assert!(result.is_err(), "{result:?}");
        assert!(host.events.is_empty());
        assert!(!db.has_mutation_receipt("owner", &root(), "copy").unwrap());
    }
    #[test]
    fn guards_rename_read() {
        check("rename", "read")
    }
    #[test]
    fn guards_rename_control() {
        check("rename", "control")
    }
    #[test]
    fn guards_rename_neither() {
        check("rename", "neither")
    }
    #[test]
    fn guards_rename_profile() {
        check("rename", "profile")
    }
    #[test]
    fn guards_rename_epoch() {
        check("rename", "epoch")
    }
    #[test]
    fn guards_rename_first() {
        check("rename", "first")
    }
    #[test]
    fn guards_rename_second() {
        check("rename", "second")
    }
    #[test]
    fn guards_rename_wrong_session() {
        check("rename", "wrong_session")
    }
    #[test]
    fn guards_rename_malformed() {
        check("rename", "malformed")
    }
    #[test]
    fn guards_voice_read() {
        check("voice", "read")
    }
    #[test]
    fn guards_voice_control() {
        check("voice", "control")
    }
    #[test]
    fn guards_voice_neither() {
        check("voice", "neither")
    }
    #[test]
    fn guards_voice_profile() {
        check("voice", "profile")
    }
    #[test]
    fn guards_voice_epoch() {
        check("voice", "epoch")
    }
    #[test]
    fn guards_voice_first() {
        check("voice", "first")
    }
    #[test]
    fn guards_voice_second() {
        check("voice", "second")
    }
    #[test]
    fn guards_voice_wrong_session() {
        check("voice", "wrong_session")
    }
    #[test]
    fn guards_voice_malformed() {
        check("voice", "malformed")
    }
    #[test]
    fn guards_archive_read() {
        check("archive", "read")
    }
    #[test]
    fn guards_archive_control() {
        check("archive", "control")
    }
    #[test]
    fn guards_archive_neither() {
        check("archive", "neither")
    }
    #[test]
    fn guards_archive_profile() {
        check("archive", "profile")
    }
    #[test]
    fn guards_archive_epoch() {
        check("archive", "epoch")
    }
    #[test]
    fn guards_archive_first() {
        check("archive", "first")
    }
    #[test]
    fn guards_archive_second() {
        check("archive", "second")
    }
    #[test]
    fn guards_archive_wrong_session() {
        check("archive", "wrong_session")
    }
    #[test]
    fn guards_archive_malformed() {
        check("archive", "malformed")
    }
    #[test]
    fn guards_sidebar_read() {
        check("sidebar", "read")
    }
    #[test]
    fn guards_sidebar_control() {
        check("sidebar", "control")
    }
    #[test]
    fn guards_sidebar_neither() {
        check("sidebar", "neither")
    }
    #[test]
    fn guards_sidebar_profile() {
        check("sidebar", "profile")
    }
    #[test]
    fn guards_sidebar_epoch() {
        check("sidebar", "epoch")
    }
    #[test]
    fn guards_sidebar_first() {
        check("sidebar", "first")
    }
    #[test]
    fn guards_sidebar_second() {
        check("sidebar", "second")
    }
    #[test]
    fn guards_sidebar_wrong_session() {
        check("sidebar", "wrong_session")
    }
    #[test]
    fn guards_sidebar_malformed() {
        check("sidebar", "malformed")
    }
    #[test]
    fn guards_rewind_read() {
        check("rewind", "read")
    }
    #[test]
    fn guards_rewind_control() {
        check("rewind", "control")
    }
    #[test]
    fn guards_rewind_neither() {
        check("rewind", "neither")
    }
    #[test]
    fn guards_rewind_profile() {
        check("rewind", "profile")
    }
    #[test]
    fn guards_rewind_epoch() {
        check("rewind", "epoch")
    }
    #[test]
    fn guards_rewind_first() {
        check("rewind", "first")
    }
    #[test]
    fn guards_rewind_second() {
        check("rewind", "second")
    }
    #[test]
    fn guards_rewind_wrong_session() {
        check("rewind", "wrong_session")
    }
    #[test]
    fn guards_rewind_malformed() {
        check("rewind", "malformed")
    }
    #[test]
    fn guards_project_read() {
        check("project", "read")
    }
    #[test]
    fn guards_project_control() {
        check("project", "control")
    }
    #[test]
    fn guards_project_neither() {
        check("project", "neither")
    }
    #[test]
    fn guards_project_profile() {
        check("project", "profile")
    }
    #[test]
    fn guards_project_epoch() {
        check("project", "epoch")
    }
    #[test]
    fn guards_project_first() {
        check("project", "first")
    }
    #[test]
    fn guards_project_second() {
        check("project", "second")
    }
    #[test]
    fn guards_project_wrong_session() {
        check("project", "wrong_session")
    }
    #[test]
    fn guards_project_malformed() {
        check("project", "malformed")
    }
}

#[test]
fn compacted_has_distinct_detail() {
    for (role, compacted) in [("user", 1), ("user", 0), ("assistant", 1)] {
        let db = database();
        append(
            &db,
            &root(),
            json!({"role":role,"active":0,"compacted":compacted,"content":"obsolete"}),
        );
        let error = history_session(
            &store(db),
            4,
            "work",
            &actor(&["read", "control"]),
            &request("rewind"),
            &mut Host::default(),
        )
        .unwrap_err();
        assert_eq!(error.field.as_deref(), Some("target_message_id"));
        assert_eq!(
            error.detail.as_deref() == Some(COMPACTED_TARGET_DETAIL),
            role == "user" && compacted == 1
        );
    }
}
#[test]
fn inactive_project_is_rejected_before_storage() {
    let db = store(database());
    let mut host = Host {
        fail: Some("retired"),
        ..Default::default()
    };
    let err = history_session(
        &db,
        4,
        "work",
        &actor(&["read", "control"]),
        &request("project"),
        &mut host,
    )
    .unwrap_err();
    assert_eq!(err.reason, "invalid_project");
    assert!(host.events.is_empty());
    assert_eq!(host.checks.get(), 1);
}
#[test]
fn other_operations_pass_to_host() {
    let db = store(database());
    let mut host = Host::default();
    let mut h = WithHistory {
        runtime: &db,
        host: &mut host,
        profile: "work",
        epoch: 4,
    };
    for op in [
        "branch",
        "model",
        "workspace",
        "reset",
        "delete",
        "import",
        "compress",
        "other",
    ] {
        assert_eq!(
            h.call(
                &actor(&["read", "control"]),
                "session.mutate",
                &json!({"operation":op})
            )
            .unwrap_err()
            .reason,
            "host_fallback"
        )
    }
    assert_eq!(h.host.checks.get(), 0)
}
