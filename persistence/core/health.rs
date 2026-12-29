//! Read-only readiness contract. A probe must never initialize, migrate or repair a store.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StorageState {
    Ok,
    Corrupt,
}

impl StorageState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Corrupt => "corrupt",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProbeStatus {
    Ok,
    Degraded,
}

impl ProbeStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Degraded => "degraded",
        }
    }
}

/// Detail contains a status label or failure class, never a driver message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StorageProbe {
    pub status: ProbeStatus,
    pub detail: Option<String>,
}

impl StorageProbe {
    pub fn healthy() -> Self {
        Self {
            status: ProbeStatus::Ok,
            detail: None,
        }
    }
    pub fn not_initialized() -> Self {
        Self {
            status: ProbeStatus::Ok,
            detail: Some("not initialized".into()),
        }
    }
    pub fn corrupt() -> Self {
        Self::degraded("corrupt")
    }
    pub fn degraded(error_class: &str) -> Self {
        Self {
            status: ProbeStatus::Degraded,
            detail: Some(error_class.into()),
        }
    }
}

pub trait StorageHealth {
    /// In-memory state only. Once structural damage is detected this stays corrupt.
    fn storage_state(&self) -> StorageState;
    /// Whether the store exists, without opening it.
    fn initialized(&self) -> bool;
    /// An absent store is healthy but not initialized. A latched store is degraded.
    /// Otherwise perform a single read, latching any newly detected structural damage.
    fn probe(&self) -> StorageProbe;
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn readiness_is_independent_of_existence() {
        assert_eq!(StorageProbe::healthy().detail, None);
        let empty = StorageProbe::not_initialized();
        assert_eq!(empty.status.as_str(), "ok");
        assert_eq!(empty.detail.as_deref(), Some("not initialized"));
        let corrupt = StorageProbe::corrupt();
        assert_eq!(corrupt.status.as_str(), "degraded");
        assert_eq!(
            corrupt.detail.as_deref(),
            Some(StorageState::Corrupt.as_str())
        );
        assert_eq!(
            StorageProbe::degraded("DiskFull").detail.as_deref(),
            Some("DiskFull")
        );
    }
}
