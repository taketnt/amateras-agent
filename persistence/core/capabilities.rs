//! Every persistence backend explicitly declares each supported behavior.
//! Backends must not infer these promises from the type or name of a store.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PersistenceCapabilities {
    pub full_text_search: bool,
    pub substring_search: bool,
    pub transactional_claims: bool,
    pub cross_process: bool,
    pub remote: bool,
    /// Committed state survives closing and reopening the same store.
    pub reopen_durability: bool,
    /// Epoch, revision and generation checks reject stale mutations.
    pub authority_fences: bool,
    /// Admissions, their order and unresolved executions survive restart.
    pub durable_admissions: bool,
    /// Each write commits its deduplication receipt in the same transaction.
    pub receipted_writes: bool,
    /// Physical inspection, repair, maintenance, backup and restore are available.
    pub physical_admin: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn independent_capabilities() {
        let local = PersistenceCapabilities {
            full_text_search: true,
            substring_search: false,
            transactional_claims: false,
            cross_process: false,
            remote: false,
            reopen_durability: false,
            authority_fences: true,
            durable_admissions: false,
            receipted_writes: false,
            physical_admin: false,
        };
        let durable = PersistenceCapabilities {
            reopen_durability: true,
            ..local
        };
        assert_ne!(local, durable);
        assert!(durable.full_text_search && !durable.substring_search);
        assert!(durable.authority_fences && !durable.durable_admissions);
        assert!(!durable.receipted_writes && !durable.physical_admin);
    }
}
