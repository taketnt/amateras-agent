//! Backend assembly contracts. A handle binds every repository to one profile.
use super::{
    admin::{AdminUnsupported, ProfileRepairAdmin, StoreAdmin},
    capabilities::PersistenceCapabilities,
    context::ProfileScope,
    errors::PersistenceError,
    health::StorageHealth,
};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdminTarget<'a> {
    Profile(&'a ProfileScope),
    File(&'a Path),
}

// Each repository has a distinct associated type, allowing concrete backends
// to expose their own handles without type erasure or runtime lookup.
macro_rules! repositories {
    ($($name:ident : $repository:ident $(=> $bound:path)?),* $(,)?) => {
        $(
            type $repository $(: $bound)?;
            fn $name(&self) -> &Self::$repository;
        )*
    };
}

pub trait PersistenceStore {
    fn scope(&self) -> &ProfileScope;
    fn read_only(&self) -> bool;
    fn capabilities(&self) -> PersistenceCapabilities;
    fn health(&self) -> &dyn StorageHealth;
    fn aio(&self) -> &super::aio::AwaitableStore;
    repositories! {

        sessions: SessionRepository => crate::persistence::conversation::sessions::SessionRepository,
        messages: MessageRepository => crate::persistence::conversation::messages::MessageRepository,
        lineage: LineageRepository => crate::persistence::conversation::lineage::LineageRepository,
        search: SessionSearch => crate::persistence::conversation::search::SessionSearch,
        usage: UsageRepository => crate::persistence::conversation::usage::UsageRepository,
        usage_analytics: UsageAnalytics => crate::persistence::conversation::usage::UsageAnalytics,
        admissions: AdmissionRepository => crate::persistence::authority::admissions::AdmissionRepository,
        runtime: SessionRuntimeRepository => crate::persistence::authority::runtime::SessionRuntimeRepository,
        bindings: SessionBindingRepository => crate::persistence::authority::bindings::SessionBindingRepository,
        coordination: CoordinationRepository => crate::persistence::authority::coordination::CoordinationRepository,
        routing: RoutingRepository => crate::persistence::gateway::routing::RoutingRepository,
        hosted_rooms: HostedRoomRepository => crate::persistence::gateway::hosted_rooms::HostedRoomRepository,
        hosted_room_peers: HostedRoomPeerRepository => crate::persistence::gateway::hosted_rooms::HostedRoomPeerRepository,
        hosted_room_replicas: HostedRoomReplicaRepository => crate::persistence::gateway::hosted_rooms::HostedRoomReplicaRepository,
        hosted_room_driver: HostedRoomDriverRepository => crate::persistence::gateway::hosted_rooms::HostedRoomDriverRepository,
        hosted_room_policy: HostedRoomPolicyRepository => crate::persistence::gateway::hosted_rooms::HostedRoomPolicyRepository,
        hosted_room_attachments: HostedRoomAttachmentRepository => crate::persistence::gateway::hosted_rooms::HostedRoomAttachmentRepository,
        worker_executions: WorkerExecutionRepository => crate::persistence::workers::executions::WorkerExecutionRepository,
        maintenance: SessionMaintenance => crate::persistence::housekeeping::maintenance::SessionMaintenance,
        state_meta: StateMetaRepository => crate::persistence::housekeeping::state_meta::StateMetaRepository,
        profile_identity: ProfileIdentityRepository => crate::persistence::housekeeping::profile_identity::ProfileIdentityRepository,
    }
    /// A match requires the same generation. A replacement separates old
    /// handles from new ones even when both use the same profile path.
    fn serves_same_store(&self, other: &Self) -> bool;
}

pub trait PersistenceBackend {
    type Store: PersistenceStore;
    type Admin: StoreAdmin;
    type Repair: ProfileRepairAdmin;

    fn capabilities(&self) -> PersistenceCapabilities;
    /// Bind without opening or modifying any physical store.
    fn open(&self, scope: &ProfileScope) -> Result<Self::Store, PersistenceError>;
    /// Return AdminUnsupported for a backend without physical_admin.
    fn open_store_admin(
        &self,
        target: AdminTarget<'_>,
        read_only: bool,
    ) -> Result<Self::Admin, AdminUnsupported>;
    fn open_profile_repair(
        &self,
        scope: &ProfileScope,
        read_only: bool,
    ) -> Result<Self::Repair, AdminUnsupported>;
    /// Release held references. Reject if reopen_durability is unavailable.
    fn reopen(&mut self) -> Result<(), PersistenceError>;
    /// Release resources and reject subsequent use.
    fn close(&mut self) -> Result<(), PersistenceError>;
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn profile_and_single_file_are_distinct_targets() {
        let scope = ProfileScope::new(Path::new("."), "main").unwrap();
        let alias = ProfileScope::new(Path::new("."), "alias").unwrap();
        assert_eq!(AdminTarget::Profile(&scope), AdminTarget::Profile(&alias));
        assert_ne!(
            AdminTarget::Profile(&scope),
            AdminTarget::File(scope.profile_dir())
        );
    }
}
