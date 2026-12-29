use amateras_agent::{
    approval::gate::Choice,
    gateway::{
        approval_actor::{Authority, Scope},
        slash_access::{ChatKind, SlashAccessPolicy},
    },
};
use serde_json::json;
fn group() -> Scope {
    Scope::new("slack", "T1", "C1", ChatKind::Group).unwrap()
}

#[test]
fn explicit_list_and_scoped_admin() {
    let g = group();
    let a = Authority::new(
        g.clone(),
        Some("requester"),
        &json!({"approvers":["delegate"]}),
        &json!({"allow_admin_from":"direct","group_allow_admin_from":"admin"}),
    )
    .unwrap();
    assert!(a.is_request_scoped());
    for u in ["requester", "admin", "delegate"] {
        assert!(a.may_answer(&g.sender(u).unwrap(), Choice::Once, true))
    }
    for u in ["direct", "other"] {
        assert!(!a.may_answer(&g.sender(u).unwrap(), Choice::Deny, true))
    }
    for (platform, workspace, chat, kind) in [
        ("slack", "T2", "C1", ChatKind::Group),
        ("slack", "T1", "C2", ChatKind::Group),
        ("teams", "T1", "C1", ChatKind::Group),
        ("slack", "T1", "C1", ChatKind::Direct),
    ] {
        let foreign = Scope::new(platform, workspace, chat, kind).unwrap();
        for id in ["requester", "admin", "delegate"] {
            assert!(!a.may_answer(&foreign.sender(id).unwrap(), Choice::Always, true))
        }
    }
}
#[test]
fn wildcard_obeys_specific_command() {
    let g = group();
    let a = Authority::new(
        g.clone(),
        Some("owner"),
        &json!({}),
        &json!({"group_allow_admin_from":"admin","group_user_allowed_commands":"/Deny"}),
    )
    .unwrap();
    assert!(!a.is_request_scoped());
    let member = g.sender("member").unwrap();
    assert!(a.may_answer(&member, Choice::Deny, true));
    assert!(!a.may_answer(&member, Choice::Deny, false));
    assert!(!a.may_answer(&member, Choice::Once, true));
    assert!(!a.may_answer(&g.sender("owner").unwrap(), Choice::Session, true));
    assert!(a.may_answer(&g.sender("admin").unwrap(), Choice::Once, true));
}
#[test]
fn approvers_only_never_auto_grants_the_requester() {
    let g = group();
    for list in [json!(["*"]), json!(["delegate"])] {
        let a = Authority::new(
            g.clone(),
            Some("owner"),
            &json!({"approvers":list,"approvers_only":true}),
            &json!({"group_allow_admin_from":"admin"}),
        )
        .unwrap();
        let owner = g.sender("owner").unwrap();
        assert!(!a.may_answer(&owner, Choice::Once, true));
        assert!(a.may_answer(&owner, Choice::Deny, true));
        assert!(!a.may_answer(&owner, Choice::Deny, false));
        assert!(a.may_answer(&g.sender("admin").unwrap(), Choice::Session, true));
        assert_eq!(
            a.may_answer(&g.sender("delegate").unwrap(), Choice::Once, true),
            list[0] == "delegate"
        );
    }
}
#[test]
fn dm_inherits_commands_but_not_admins() {
    let p=SlashAccessPolicy::from_extra(&json!({"allow_admin_from":"d","group_allow_admin_from":"g","group_user_allowed_commands":["/Approve"]}),ChatKind::Direct).unwrap();
    for c in ["approve", "deny", "help", "whoami"] {
        assert!(p.can_run("g", c))
    }
    assert!(!p.can_run("g", "stop"));
    assert!(p.can_run("d", "stop"));
}
#[test]
fn missing_sender_and_invalid_config() {
    let g = group();
    let a = Authority::new(g.clone(), None, &json!({"approvers":[]}), &json!({})).unwrap();
    assert!(!a.may_answer(&g.sender("other").unwrap(), Choice::Once, true));
    for s in ["", " ", "*", "x\n"] {
        assert!(g.sender(s).is_err());
        assert!(Scope::new("slack", s, "C", ChatKind::Direct).is_err());
    }
    assert!(Authority::new(
        g.clone(),
        None,
        &json!({"approvers_only":"true"}),
        &json!({})
    )
    .is_err());
    assert!(Authority::new(g, None, &json!({}), &json!({"group_allow_admin_from":[{}]})).is_err());
}
