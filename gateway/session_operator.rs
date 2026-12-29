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
