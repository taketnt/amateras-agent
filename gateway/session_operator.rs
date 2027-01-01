use super::session_contract::{AuthorityRefusal, SessionRef, SessionResult};
use crate::persistence::authority::admissions::AdmissionRecord;
use serde_json::json;
pub const LOCAL_INPUT_FIELDS: &[&str] = &[
    "text",
    "attachments_v1",
    "finite",
    "unattended",
    "hermes_launched",
    "surface_v1",
    "display_v1",
    "cli_turn_v1",
    "kanban_card_v1",
];
fn valid(row: &AdmissionRecord) -> bool {
    row.payload.contains_key("text")
        && row
            .payload
            .keys()
            .all(|k| k == "local_operator_v1" || LOCAL_INPUT_FIELDS.contains(&k.as_str()))
}
pub fn is_viewer_input(row: &AdmissionRecord) -> bool {
    !row.request_id.starts_with("hosted:") && valid(row)
}
/// The source owner comes from the live session, never from the submitted payload.
pub fn check_local_input_for_owner(
    target: &SessionRef,
    row: &AdmissionRecord,
    source_owner: &str,
    rule: Option<&crate::session_rules::legacy_local::OwnerRule>,
) -> SessionResult<()> {
    check_local_input(target, row, |principal| {
        !source_owner.is_empty()
            && !principal.is_empty()
            && super::owner_identity::same_owner(source_owner, principal, rule)
    })
}

pub fn check_local_input(
    target: &SessionRef,
    row: &AdmissionRecord,
    same_owner: impl FnOnce(&str) -> bool,
) -> SessionResult<()> {
    let allowed = match row.payload.get("local_operator_v1") {
        Some(stamp) => {
            stamp
                == &json!({"profile_id":target.profile_id,"session_id":target.session_id,"principal_id":row.principal_id})
        }
        None => same_owner(&row.principal_id),
    };
    if !allowed || !valid(row) || row.target_session_id != target.session_id {
        return Err(AuthorityRefusal::new("permission_denied"));
    }
    Ok(())
}

#[test]
fn operator_stamp_is_exact_and_does_not_claim_hosted_inputs() {
    use crate::persistence::authority::admissions::{AdmissionIntent, AdmissionStatus};
    let target = SessionRef {
        profile_id: "p".into(),
        session_id: "s".into(),
    };
    let mut row = AdmissionRecord {
        seq: 1,
        admission_id: "a".into(),
        request_id: "r".into(),
        principal_id: "u".into(),
        target_session_id: "s".into(),
        payload: json!({"text":"local"}).as_object().unwrap().clone(),
        intent: AdmissionIntent::Queue,
        status: AdmissionStatus::Queued,
        outcome: None,
        owner_epoch: None,
        generation: None,
        started_at: None,
    };
    assert!(is_viewer_input(&row));
    assert!(check_local_input_for_owner(&target, &row, "u", None).is_ok());
    assert!(check_local_input_for_owner(&target, &row, "other", None).is_err());
    row.payload.insert(
        "local_operator_v1".into(),
        json!({"profile_id":"p","session_id":"s","principal_id":"u"}),
    );
    assert!(check_local_input_for_owner(&target, &row, "other", None).is_ok());
    row.payload.get_mut("local_operator_v1").unwrap()["principal_id"] = json!("other");
    assert!(check_local_input_for_owner(&target, &row, "u", None).is_err());
    row.request_id = "hosted:r".into();
    assert!(!is_viewer_input(&row));
    row.request_id = "r".into();
    row.payload.insert("local_automation_v1".into(), json!({}));
    assert!(!is_viewer_input(&row));
}

crate::native::inputs::required! {
    Payload {
        local_operator_v1,
    }
    Row {
        payload,
        principal_id,
        request_id,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Payload {
        local_operator_v1 ["local_operator_v1"],
    }
}
