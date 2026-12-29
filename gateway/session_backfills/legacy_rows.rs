//! Idempotent repairs run while the profile owner holds the database.
use crate::persistence::conversation::{lineage::LineageRepository, sessions::SessionRepository};
pub fn backfill_legacy_session_owners(store: &impl SessionRepository) -> i64 {
    let Ok(Some(stamp)) = store.store_owner() else {
        return 0;
    };
    if stamp.is_empty() {
        return 0;
    }
    store
        .backfill_session_owners(Some(stamp))
        .unwrap_or_default()
}
pub fn backfill_compression_created_sources(store: &impl LineageRepository) -> i64 {
    store.stamp_legacy_compression_chains().unwrap_or_default()
}
