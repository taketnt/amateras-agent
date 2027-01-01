//! Pure lease decisions. The caller serializes updates under its launcher record lock.
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
pub fn ns_tag(namespace: Option<&str>) -> String {
    namespace
        .map(|ns| {
            format!(
                "-n{}",
                &format!("{:x}", Sha256::digest(ns.as_bytes()))[..12]
            )
        })
        .unwrap_or_default()
}
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Process {
    pub pid: u32,
    pub started: u64,
    pub namespace: Option<String>,
}
impl Process {
    pub fn valid(&self) -> bool {
        self.pid > 0 && self.started > 0
    }
    pub fn lease_path(&self, record: &Path) -> Option<PathBuf> {
        if !self.valid() {
            return None;
        }
        Some(record.with_file_name(format!(
            "{}@{}{}.lease",
            record.file_stem()?.to_str()?,
            self.pid,
            ns_tag(self.namespace.as_deref())
        )))
    }
}
#[derive(Clone)]
pub struct Lease {
    pub holder: Process,
    pub browser: Process,
    pub profile: PathBuf,
}
pub fn other_live_holders<'a>(
    leases: &'a [Lease],
    current: &Lease,
    alive: impl Fn(&Process) -> Option<bool>,
) -> Vec<&'a Lease> {
    let mut other: Vec<_> = leases
        .iter()
        .filter(|l| {
            l.profile == current.profile
                && l.holder != current.holder
                && (l.holder.namespace != current.holder.namespace
                    || l.browser == current.browser && alive(&l.holder) != Some(false))
        })
        .collect();
    other.sort_by_key(|l| l.holder.pid.to_string());
    other
}
pub enum Release {
    Stop,
    HandOver(Process),
    Keep,
}
pub fn successor(
    current: &Lease,
    others: &[&Lease],
    alive: impl Fn(&Process) -> Option<bool>,
) -> Release {
    if !current.holder.valid()
        || !current.browser.valid()
        || current.browser.namespace != current.holder.namespace
        || alive(&current.browser) != Some(true)
    {
        return Release::Keep;
    }
    if others.is_empty() {
        return Release::Stop;
    }
    for l in others {
        if l.browser == current.browser
            && l.holder.valid()
            && l.holder.namespace == current.holder.namespace
            && l.profile == current.profile
            && alive(&l.holder) == Some(true)
        {
            return Release::HandOver(l.holder.clone());
        }
    }
    Release::Keep
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        ns,
        pid,
    }
}

pub const NT_LOCK_TIMEOUT_S: f64 = 30.0;

crate::native::inputs::required! {
    Holder {
        holder_pid,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Lease {
        holder_pid,
        holder_start_time,
        start_time,
    }
}

crate::native::inputs::checks! {
    Lease {
        start_time_is_not_null ["start_time"] ne => null,
    }
}
