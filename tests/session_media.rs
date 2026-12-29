use amateras_agent::session_rules::{
    automation::*, checkpoints::*, media::*, surfaces::*, voice_transcripts::*,
};
use serde_json::{json, Value};
use std::path::Path;
#[test]
fn surfaces_preserve_provenance() {
    assert_eq!(created_surface(None), None);
    for s in ["", "unknown", "local"] {
        assert_eq!(created_surface(Some(s)), None)
    }
    assert_eq!(created_surface(Some("gui")), Some("desktop"));
    for s in ["tool", "oneshot", "acp", "cli", "tui", "custom"] {
        assert_eq!(created_surface(Some(s)), Some(s))
    }
    assert!(!STORED_AS_LOCAL.contains(&"tool"));
}
#[test]
fn only_assistant_with_real_checkpoint_supersedes() {
    let valid = json!({"type":"compaction","encrypted_content":"abc"});
    let empty = json!({"type":"compaction","encrypted_content":" \n"});
    let text = json!({"type":"text","text":"hi"});
    let messages = [
        json!({"role":"assistant","items":[text,valid]}),
        json!({"role":"assistant","items":[empty]}),
        json!({"role":"user","items":[valid]}),
        Value::Null,
    ];
    assert_eq!(newest_checkpoint_carrier(&messages, "items"), Some(0));
    assert_eq!(newest_checkpoint_carrier(&messages, "other"), None);
    assert_eq!(
        without_checkpoints(&messages[0]["items"]),
        Some(vec![text.clone()])
    );
    assert_eq!(without_checkpoints(&messages[1]["items"]), Some(vec![]));
    assert_eq!(without_checkpoints(&json!([text])), None);
}
#[test]
fn media_discovery_is_limited_to_the_profile() {
    let root = Path::new("/profile/native-inputs");
    let digest = "a".repeat(64);
    let doc = format!("{}/{digest}/請求書.pdf", root.display());
    let image = format!("{}/{digest}/api_{}.webp", root.display(), "b".repeat(32));
    let mut text = String::new();
    for path in [
        &doc,
        &image,
        &format!("/other/{digest}/a"),
        &format!("/profile/native-inputs/{digest}/.."),
        &format!("/profile/native-inputs/{}/x", "z".repeat(64)),
    ] {
        text.push_str(&format!("{HOSTED_DOCUMENT_LINE}{path}\n"));
    }
    let p = json!({"text":text,"attachments_v1":{"media":[1,2]},"native_text_v1":{"media":[3]}});
    assert_eq!(
        hosted_document_references("hosted:1", &p, root),
        [json!({"path":doc,"sha256":digest})]
    );
    assert!(hosted_document_references("api:1", &p, root).is_empty());
    assert_eq!(
        admission_media_references(&p),
        [json!(1), json!(2), json!(3)]
    );
}
#[test]
fn archive_markers_accept_both_separators() {
    let texts = [
        r"C:\cache\spillover\\file.json other/spillover/x_1.txt",
        "cache/pruned/log.md spillover/file.json pruned/skip.txt spillover/..",
    ];
    assert_eq!(archive_refs_in_text(&texts).len(), 3);
    assert_eq!(
        retirement_candidates_in_text(&texts),
        ["file.json", "x_1.txt", "cache/pruned/log.md"]
            .map(str::to_owned)
            .into()
    );
    assert_eq!(
        spillover_names_in_text(&texts),
        ["file.json", "x_1.txt"].map(str::to_owned).into()
    );
}
#[test]
fn overlaps_require_two_lines_and_stop_at_a_gap() {
    assert_eq!(
        merge_voice_windows(&["a\r\nb\nc", "b\nc\nd", "d\ne"]),
        "a\nb\nc\nd\nd\ne"
    );
    assert_eq!(merge_voice_windows(&["a\nb", "", "a\nb"]), "a\nb\na\nb");
    let long = format!("skip{}", "語".repeat(VOICE_CONTEXT_LIMIT));
    assert_eq!(merge_voice_windows(&[&long]), "語".repeat(6000));
}
#[test]
fn spoken_metadata_does_not_leak_into_display_or_unrelated_threads() {
    let m = json!({"display_metadata":{"voice_live_transcript":"secret","thread":"a"}});
    assert_eq!(
        without_voice_transcript(&m),
        json!({"display_metadata":{"thread":"a"}})
    );
    assert_eq!(
        m["display_metadata"][VOICE_TRANSCRIPT_METADATA_KEY],
        "secret"
    );
    let batch = [
        m["display_metadata"].clone(),
        json!({"thread":"b","voice_live_transcript":"next"}),
    ];
    assert_eq!(
        merged_batch_display_metadata(&batch),
        Some(json!({"voice_live_transcript":"secret\nnext"}))
    );
    assert!(merged_batch_display_metadata(&[json!({"x":1}), json!({"x":2})]).is_none());
    assert!(merged_batch_display_metadata(&[json!({}), Value::Null]).is_none());
}
#[test]
fn voice_budget_skips_oversize_lines_instead_of_cutting_them() {
    let msg = json!({"role":"user","content":"内容","display_metadata":{"voice_live_transcript":"Assistant: x\nUser: already\nUser: 甲\nUser: this one is too long\nUser: 乙"}});
    let excluded = ["User: already".into()].into();
    let expected="内容\n[Spoken in the live voice call before this message (transcript, newest last):\nUser: 甲\nUser: 乙\n]";
    assert_eq!(
        user_row_content(&msg, None, Some(&excluded), Some(expected.chars().count())),
        expected
    );
    assert_eq!(user_row_content(&msg, None, None, Some(1)), "内容");
    assert_eq!(
        user_row_content(&msg, Some(&json!([1])), None, None),
        json!([1])
    );
}
#[test]
fn goal_carries_frozen_gates_and_wait_state() {
    let state=GoalState::from_json(&json!({"goal":"進行🌱","contract":{"outcome":" done "},"subgoals":[" x ",""],"waiting_on_pid":"17","gates":[{"command":"check","frozen":{"path":"hash"},"last_exit_code":0},{"command":" "}]}).to_string()).unwrap();
    let v = state.as_value();
    assert_eq!(v["contract"]["outcome"], "done");
    assert_eq!(v["waiting_on_pid"], 17);
    assert_eq!(v["gates"][0]["timeout_seconds"], 300);
    assert_eq!(v["gates"][0]["last_exit_code"], 0);
    assert_eq!(v["gates"][0]["frozen"]["path"], "hash");
    assert_eq!(v["gates"].as_array().unwrap().len(), 1);
    assert_eq!(v["subgoals"], json!(["x"]));
    assert_eq!(goal_round_key(&state), "f0e54cff69914eb9");
    assert_eq!(GoalState::from_json(&state.to_json()).unwrap(), state);
    assert_eq!(
        goal_round_key(&GoalState::from_json(r#"{"edited_round_key":"manual"}"#).unwrap()),
        "manual"
    );
    assert!(GoalState::from_json(r#"{"round":"bad"}"#).is_err());
}
#[test]
fn loop_distinguishes_unlimited_and_missing_budget() {
    assert_eq!(
        LoopState::from_json("{}").unwrap().as_value()["max_ticks"],
        100
    );
    let s=LoopState::from_json(r#"{"max_ticks":0,"route":{"chat_id":"123"},"queued_turn":"id","quiet":true,"awaiting_response":true}"#).unwrap();
    assert_eq!(s.as_value()["max_ticks"], 0);
    assert_eq!(s.as_value()["queued_turn"], "id");
    assert_eq!(s.as_value()["route"]["chat_id"], "123");
    assert_eq!(LoopState::from_json(&s.to_json()).unwrap(), s);
    let h =
        HeartbeatState::from_json(r#"{"prompt":"check","interval_seconds":"12","fire_count":1}"#)
            .unwrap();
    assert_eq!(h.as_value()["interval_seconds"], 12);
    assert_eq!(HeartbeatState::from_json(&h.to_json()).unwrap(), h);
}
#[test]
fn folded_completion_preserves_only_its_own_identity() {
    let id = process_completion_identity("声", &json!(0)).unwrap();
    assert_eq!(
        encode_completion_identity(&id),
        r#"["completion","\u58f0",0]"#
    );
    assert!(process_completion_identity("x", &Value::Null).is_none());
    for source in ["local", "native"] {
        let descriptor = json!({"identity":"self","identities":["early","self"]});
        let p = if source == "local" {
            json!({"local_automation_v1":descriptor})
        } else {
            json!({"native_text_v1":{"automation":descriptor}})
        };
        assert!(admits_identity(&p, "early"));
        let f = folded_payload(p);
        assert!(!admits_identity(&f, "early"));
        assert!(admits_identity(&f, "self"));
        assert_eq!(f["text"], FOLDED_COMPLETION_TEXT);
    }
    assert!(!admits_identity(&json!({"native_text_v1":true}), "x"));
}
