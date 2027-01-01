//! Bounded projection of host DXGI observations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Adapter {
    pub description: String,
    pub vendor_id: u32,
    pub dedicated_bytes: u64,
    pub shared_bytes: u64,
    pub software: bool,
}
impl Adapter {
    pub fn new(
        description: &str,
        vendor_id: u32,
        dedicated_bytes: u64,
        shared_bytes: u64,
        flags: u32,
    ) -> Self {
        Self {
            description: description.into(),
            vendor_id,
            dedicated_bytes,
            shared_bytes,
            software: flags & 2 != 0,
        }
    }
    pub fn memory_bytes(&self) -> u64 {
        self.dedicated_bytes.saturating_add(self.shared_bytes)
    }
}
/// None ends enumeration. A missing descriptor skips just that entry.
pub fn windows_gpu_adapters(
    mut read: impl FnMut(usize) -> Option<Result<Adapter, ()>>,
) -> Vec<Adapter> {
    (0..16)
        .map_while(&mut read)
        .filter_map(Result::ok)
        .collect()
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    Adapter {
        description,
        vendor_id,
        dedicated_bytes,
        shared_bytes,
        software,
    }
}

pub const MAX_ADAPTERS: usize = 16;
