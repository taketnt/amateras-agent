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

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct SyncState {
        manifest: std::collections::BTreeMap<String, String>,
        quiet: bool,
        reference_inventory: serde_json::Map<String, serde_json::Value> => {},
        skipped: i64 => 0,
        copied: Vec<String> => [],
        updated: Vec<String> => [],
        user_modified: Vec<String> => [],
        suppressed: Vec<String> => [],
        relocated: Vec<String> => [],
        shadowed_by_external: Vec<String> => [],
        active_index: Option<std::collections::BTreeMap<String, Vec<std::path::PathBuf>>> => null,
        hub_paths: std::collections::BTreeSet<String> => [],
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        hash,
        paths,
    }
    Result {
        optional_provenance_backfilled,
    }
}

crate::native::inputs::required! {
    Entry {
        paths,
    }
    Inventory {
        paths,
    }
    Result {
        cleaned,
        copied,
        skipped,
        total_bundled,
        updated,
        user_modified,
    }
}
