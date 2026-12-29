use amateras_agent::plugins::platforms::slack::{
    adapter_slash_lane::SlashHandoffLanes,
    adapter_slash_payload::{slash_command_text, slash_thread_id},
    adapter_slash_reply::{answered_privately, queued_text_is_private, PrivateReply, ReplyOwner},
};
use serde_json::json;
use std::collections::HashMap;

#[test]
fn native_arguments_and_registry_mapping() {
    let registry = HashMap::from([
        ("調査".into(), "/research".into()),
        ("compact".into(), "/unused".into()),
    ]);
    for (name, text, expected) in [
        ("/queue", "  a  b  ", "/queue   a  b  "),
        ("/queue", "", "/queue"),
        ("/amateras", " 調査   日本  語  ", "/research 日本  語"),
        ("/hermes", " compact  now ", "/compress now"),
        ("", "  test  question  ", "test  question"),
        ("", "  ", "/help"),
    ] {
        assert_eq!(
            slash_command_text(&json!({"command":name,"text":text}), &registry),
            expected
        );
    }
}

#[test]
fn nested_thread_precedes_top_level_message() {
    let event = json!({"message_ts":"10.1","message":{"message_ts":"9"},"container":{"thread_ts":"7.000100"}});
    assert_eq!(slash_thread_id(&event).as_deref(), Some("7.000100"));
    assert_eq!(
        slash_thread_id(&json!({"message":{"thread_ts":23},"thread_ts":"1"})).as_deref(),
        Some("1")
    );
    assert_eq!(
        slash_thread_id(&json!({"thread_ts":"","container":{"message_ts":23}})).as_deref(),
        Some("23")
    );
    assert_eq!(slash_thread_id(&json!({})), None);
}

#[test]
fn cancelled_waiters_cannot_overtake_an_earlier_command() {
    let lanes = SlashHandoffLanes::default();
    let first = lanes.reserve("T1:C1");
    let second = lanes.reserve("T1:C1");
    let third = lanes.reserve("T1:C1");
    assert!(lanes.reserve("T2:C1").is_ready());
    assert!(first.is_ready());
    assert!(!second.is_ready());
    drop(second);
    assert!(!third.is_ready());
    let fourth = lanes.reserve("T1:C1");
    std::thread::scope(|s| {
        let work = s.spawn(move || {
            third.wait();
            third.release();
        });
        assert!(!fourth.is_ready());
        first.release();
        work.join().unwrap();
    });
    assert!(fourth.is_ready());
    fourth.release();
    assert!(lanes.reserve("T1:C1").is_ready());
}

#[test]
fn private_reply_is_not_consumed_by_initial_post_or_retry() {
    assert!(answered_privately("/queue item"));
    assert!(!answered_privately("question"));
    assert!(queued_text_is_private("[rewritten]"));
    let mut owner = ReplyOwner::new("T", "C", "U").unwrap();
    assert!(owner.slash_reply_owner("other", "C").is_err());
    assert!(owner.slash_reply_owner("T", "other").is_err());
    assert_eq!(owner.private_channel_asker("T", "C"), Some("U"));
    for _ in 0..2 {
        assert_eq!(
            owner.slash_reply_owner("T", "C"),
            Ok(Some(PrivateReply::Invocation("U")))
        );
    }
}

#[test]
fn restored_replies_stay_private_without_an_interaction_url() {
    assert!(ReplyOwner::later_reply_owner("T", "D1", "U", false).is_none());
    assert!(ReplyOwner::later_reply_owner("T", "C", "", false).is_none());
    for (late, route) in [
        (false, PrivateReply::Ephemeral("U")),
        (true, PrivateReply::DirectMessage("U")),
    ] {
        let mut owner = ReplyOwner::later_reply_owner("T", "C", "U", late).unwrap();
        assert_eq!(owner.slash_reply_owner("T", "C"), Ok(Some(route)));
    }
}
