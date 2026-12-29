//! Public SQLite façade. Rust links repositories statically, with no import-time I/O.
pub use super::_backend::{SQLiteBackend, SQLiteStore, CAPABILITY_ATTRIBUTES};
pub use super::housekeeping::{
    profile_identity::SQLiteProfileIdentityRepository, state_meta::SQLiteStateMetaRepository,
};

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    #[test]
    fn known_attributes_have_unique_names() {
        let names: HashSet<_> = CAPABILITY_ATTRIBUTES.iter().copied().collect();
        assert_eq!(names.len(), 22);
        for name in ["profile_identity", "state_meta"] {
            assert!(names.contains(name))
        }
    }
}
