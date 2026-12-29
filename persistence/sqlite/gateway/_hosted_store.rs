use super::{_hosted_rooms_common::*, _hosted_rooms_schema};
use crate::persistence::gateway::hosted_rooms::{HostedPlacement, RoomResult};
use rusqlite::{Connection, OpenFlags, TransactionBehavior};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

pub struct HostedStore {
    pub profile: PathBuf,
    pub shared: PathBuf,
    pub attachments: PathBuf,
}
impl HostedStore {
    pub fn new(profile: &Path, installation: &Path) -> Self {
        Self {
            profile: profile.into(),
            shared: installation.join("shared-state.db"),
            attachments: installation.join("hosted-room-attachments"),
        }
    }
    pub fn path(&self, p: HostedPlacement) -> &Path {
        match p {
            HostedPlacement::Profile => &self.profile,
            HostedPlacement::Shared => &self.shared,
        }
    }
    pub fn with<T>(
        &self,
        p: HostedPlacement,
        write: bool,
        f: impl FnOnce(&Connection) -> RoomResult<T>,
    ) -> RoomResult<T> {
        let mut flags = if write {
            OpenFlags::SQLITE_OPEN_READ_WRITE
        } else {
            OpenFlags::SQLITE_OPEN_READ_ONLY
        };
        if write && p == HostedPlacement::Shared {
            flags |= OpenFlags::SQLITE_OPEN_CREATE;
        }
        let mut c =
            Connection::open_with_flags(self.path(p), flags | OpenFlags::SQLITE_OPEN_NOFOLLOW)
                .map_err(sql)?;
        c.busy_timeout(Duration::from_secs(10)).map_err(sql)?;
        c.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA foreign_keys=ON;")
            .map_err(sql)?;
        let tx = c
            .transaction_with_behavior(if write {
                TransactionBehavior::Immediate
            } else {
                TransactionBehavior::Deferred
            })
            .map_err(sql)?;
        if write {
            _hosted_rooms_schema::initialize(&tx)?;
        }
        let result = f(&tx)?;
        tx.commit().map_err(sql)?;
        Ok(result)
    }
}
