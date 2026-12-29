//! A single file-bound handle implements the doctor, maintenance and backup contracts.
pub use super::_base::{AdminFile as SQLiteStoreAdmin, AdminHost, ExclusiveLease};
pub use super::_doctor::SQLiteRepairGuard;
pub use super::_maintenance::MaintenanceLock;
pub use crate::persistence::core::admin::StoreAdmin;
