use super::{skills_hub_models::Files, skills_sync_optional::tracked_files};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Install,
    Current,
    Update,
    KeepModified,
    KeepRemoved,
    RemoveUnmodified,
    Absent,
}
pub fn decide(
    previous: Option<&Files>,
    local: Option<&Files>,
    incoming: Option<&Files>,
) -> Decision {
    use Decision::*;
    match (previous, local, incoming) {
        (None, None, None) => Absent,
        (None, None, Some(_)) => Install,
        (Some(_), None, _) => KeepRemoved,
        (_, Some(have), Some(next)) if tracked_files(have) == tracked_files(next) => Current,
        (Some(old), Some(have), new) if tracked_files(old) == tracked_files(have) => {
            if new.is_some() {
                Update
            } else {
                RemoveUnmodified
            }
        }
        _ => KeepModified,
    }
}
