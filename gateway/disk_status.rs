//! Expose coarse disk usage only. The host supplies a sample for the selected home.
use serde_json::{json, Value};
use std::path::Path;
pub fn classify_disk_pressure(free_mb: Option<u64>, total_mb: Option<u64>) -> &'static str {
    let (Some(free), Some(total)) = (free_mb, total_mb.filter(|t| *t > 0)) else {
        return "unknown";
    };
    let used = (1.0 - free as f64 / total as f64) * 100.0;
    if free < 256 || (used >= 95.0 && free < 1024) {
        "critical"
    } else if free < 512 || (used >= 85.0 && free < 4096) {
        "elevated"
    } else {
        "ok"
    }
}
pub struct DiskUsage {
    pub total: u64,
    pub used: u64,
    pub free: u64,
}
pub fn collect_disk_status(home: &Path, sample: impl FnOnce(&Path) -> Option<DiskUsage>) -> Value {
    let Some(u) = sample(home).filter(|u| u.total > 0) else {
        return json!({"pressure":"unknown","free_mb":null,"total_mb":null,"used_percent":null});
    };
    let free = u.free >> 20;
    let total = u.total >> 20;
    json!({"free_mb":free,"total_mb":total,"pressure":classify_disk_pressure(Some(free),Some(total)),"used_percent":(u.used as f64/u.total as f64*1000.0).round_ties_even()/10.0})
}

pub const BYTES_PER_MB: usize = 1024 * 1024;
