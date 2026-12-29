use amateras_agent::{
    approval::gate::Choice,
    plugins::platforms::slack::{
        adapter::{event_team_id, SlackAdapter},
        gateway_env::{HomeChannel, SlackConfig},
    },
};
use serde_json::{json, Value};
use std::{collections::HashSet, time::Duration};

fn message() -> Value {
    json!({"type":"event_callback","team_id":"T2","authorizations":[{"team_id":"T1"}],
 "event":{"type":"app_mention","team":"T2","channel":"C1","user":"U1","text":"<@U9>","files":[{"user":"U9"}]}})
}
fn click() -> Value {
    json!({"type":"block_actions","team":{"id":"T1"},"user":{"id":"U1"},"channel":{"id":"C1"},"message":{"ts":"100.1"},
 "actions":[{"action_id":"hermes_approve_session","value":"not-an-identity"}]})
}

#[test]
fn installation_order_and_foreign_workspace() {
    let mut m = message();
    let a = SlackAdapter::new(&["T1", "T2"]).unwrap();
    let sender = a.message_sender(&m).unwrap();
    assert_eq!(
        (sender.workspace(), sender.channel(), sender.user()),
        ("T1", "C1", "U1")
    );
    assert_eq!(sender.event_key("E1"), "T1:E1");
    m["authorizations"] = json!([]);
    assert_eq!(a.message_sender(&m).unwrap().event_key("E1"), "T2:E1");
    m["team_id"] = json!({"id":"T3"});
    m["event"]["team"] = "T3".into();
    assert!(a.message_sender(&m).is_err());
    assert_eq!(
        event_team_id(&m, &HashSet::from(["T1".to_owned()])),
        Some("T1")
    );
    m["event"]["channel"] = "D1".into();
    assert!(SlackAdapter::new(&["T1"])
        .unwrap()
        .message_sender(&m)
        .is_err());
    assert!(SlackAdapter::new(&[]).is_err());
}
#[test]
fn rejects_unattributed_messages_and_bot_events() {
    let a = SlackAdapter::new(&["T1"]).unwrap();
    for (key, val) in [
        ("bot_id", json!("B1")),
        ("user", Value::Null),
        ("user", json!("*")),
        ("subtype", json!("message_changed")),
        ("type", json!("reaction_added")),
    ] {
        let mut m = message();
        m["event"][key] = val;
        assert!(a.message_sender(&m).is_err());
    }
    let mut s = json!({"team_id":"T1","channel_id":"D1","user_id":"U1","text":"user_id=U9"});
    assert_eq!(a.slash_sender(&s).unwrap().user(), "U1");
    s["team_id"] = "T2".into();
    assert!(a.slash_sender(&s).is_err());
}
#[test]
fn buttons_are_bound_to_workspace_sender_channel_and_card() {
    let a = SlackAdapter::new(&["T1", "T2"]).unwrap();
    let sender = a.message_sender(&message()).unwrap();
    let (mut card, rx) = sender
        .approval_card(
            "100.1",
            &json!({"approvers":[]}),
            &json!({}),
            Duration::from_secs(5),
            false,
        )
        .unwrap();
    for (path, value) in [
        ("/team/id", "T2"),
        ("/channel/id", "C2"),
        ("/user/id", "U2"),
        ("/message/ts", "100.2"),
        ("/actions/0/action_id", "hermes_approve_always"),
        ("/actions/0/action_id", "fake"),
    ] {
        let mut c = click();
        *c.pointer_mut(path).unwrap() = value.into();
        assert!(a.handle_approval_action(&mut card, &c, true).is_err());
    }
    assert!(a
        .handle_approval_action(&mut card, &click(), false)
        .is_err());
    assert!(rx.try_recv().is_err());
    assert!(a.handle_approval_action(&mut card, &click(), true).unwrap());
    assert_eq!(rx.try_recv().unwrap(), Choice::Session);
    assert!(!a.handle_approval_action(&mut card, &click(), true).unwrap());
}
#[test]
fn explicit_approval_and_deny() {
    let a = SlackAdapter::new(&["T1"]).unwrap();
    let sender = a.message_sender(&message()).unwrap();
    for (button, choice) in [
        ("hermes_approve_once", Choice::Once),
        ("hermes_approve_always", Choice::Always),
        ("hermes_deny", Choice::Deny),
    ] {
        let (mut card, rx) = sender
            .approval_card(
                "100.1",
                &json!({"approvers_only":true,"approvers":["U3"]}),
                &json!({}),
                Duration::from_secs(2),
                true,
            )
            .unwrap();
        let mut c = click();
        c["actions"][0]["action_id"] = button.into();
        c["user"]["id"] = "U3".into();
        assert!(a.handle_approval_action(&mut card, &c, true).unwrap());
        assert_eq!(rx.try_recv().unwrap(), choice);
    }
}
#[test]
fn changed_home_clears_old_user_and_workspace() {
    let mut c = SlackConfig {
        home: Some(HomeChannel {
            chat_id: "C1".into(),
            scope_id: Some("T1".into()),
            user_id: Some("U1".into()),
            ..HomeChannel::default()
        }),
        ..SlackConfig::default()
    };
    c.apply_env(|key| (key == "SLACK_HOME_CHANNEL").then(|| "C1".into()));
    assert_eq!(c.home.as_ref().unwrap().user_id.as_deref(), Some("U1"));
    assert!(!c.enabled);
    c.apply_env(|key| (key == "SLACK_HOME_CHANNEL").then(|| "C2".into()));
    let home = c.home.unwrap();
    assert_eq!(home.scope_id, None);
    assert_eq!(home.user_id, None);
}

#[test]
fn forwarded_files_retain_attribution_after_deduplication() {
    use amateras_agent::plugins::platforms::slack::{adapter_authorship::*, adapter_forwarded::*};
    let event = json!({"user":"U1","files":[{"id":"F1","user":"U1"},{"id":"F2","user":"U2"},{"id":"F3","user":"U1"}],
 "attachments":[{"is_share":true,"files":[{"id":"F1"},{"id":"F4"}]},{"is_msg_unfurl":true,"author_id":"B1","files":[{"id":"F5"}]}]});
    let files = files_with_forwarded(&event["files"], &event["attachments"]);
    assert_eq!(files.len(), 4);
    let foreign = not_senders_file(&event);
    assert_eq!(
        files
            .iter()
            .enumerate()
            .map(|(i, f)| foreign(i, f))
            .collect::<Vec<_>>(),
        [true, true, false, true]
    );
    assert!(!is_linked_message(
        &event["attachments"][1],
        &HashSet::from(["B1".to_owned()])
    ));
    assert_eq!(
        attachment_label(&json!({"name":"@git:history"})),
        "_git:history"
    );
    assert_eq!(
        slack_file_marker(&json!({"name":"[photo]\n.jpg","mimetype":"image/jpeg"})),
        "[image: photo .jpg]"
    );
}

#[test]
fn button_decision_reaches_tool_gate() {
    use amateras_agent::{
        approval::{gate::Gate, tool_policy::Policy},
        tools::calls::handle_function_call,
        Agent,
    };
    let a = SlackAdapter::new(&["T1"]).unwrap();
    let sender = a.message_sender(&message()).unwrap();
    let mut agent = Agent::default();
    agent.approvals = Gate::new(
        Policy::parse(&json!({"todo_list":"ask"})).unwrap(),
        move |_, _, permanent| {
            let (mut card, rx) = sender
                .approval_card(
                    "100.1",
                    &json!({"approvers":[]}),
                    &json!({}),
                    Duration::from_secs(2),
                    permanent,
                )
                .unwrap();
            assert!(a.handle_approval_action(&mut card, &click(), true).unwrap());
            rx.recv_timeout(Duration::from_secs(1)).unwrap()
        },
    );
    let result = handle_function_call(
        &mut agent,
        &json!({"name":"todo","arguments":json!({"todos":[{"id":"1","content":"sample"}]}).to_string()}),
    );
    assert!(result.get("error").is_none());
    assert_eq!(agent.todos.snapshot()["revision"], 1);
}
