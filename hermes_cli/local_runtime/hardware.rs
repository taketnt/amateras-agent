//! Local memory budgeting from explicit host samples. No process or driver is launched here.
use super::devices::{self, DeviceProbe, GGML_DEVICE_GPU};
pub use super::estimator::HardwareBudget;
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
const GIB: u64 = 1 << 30;
const CACHE_MIN: u64 = 512 << 20;
const CACHE_MAX: u64 = 8 << 30;
const MAX_INPUT: usize = 1 << 20;
fn fraction(x: u64, n: u64, d: u64) -> u64 {
    ((x as u128 * n as u128 / d as u128).min(u64::MAX as u128)) as u64
}
fn margin(total: u64) -> u64 {
    (2 * GIB).max(fraction(total, 9, 100))
}
fn mib(value: &str) -> Option<u64> {
    value.trim().parse::<u64>().ok()?.checked_mul(1 << 20)
}
pub fn linux_ram_from_meminfo(text: &str) -> Option<(u64, u64)> {
    if text.len() > MAX_INPUT {
        return None;
    }
    let (mut total, mut available, mut free) = (None, None, None);
    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let slot = match key {
            "MemTotal" => &mut total,
            "MemAvailable" => &mut available,
            "MemFree" => &mut free,
            _ => continue,
        };
        let mut words = value.split_whitespace();
        let Some(n) = words.next() else { continue };
        if words.next() != Some("kB") || words.next().is_some() {
            continue;
        }
        *slot = Some(n.parse::<u64>().ok()?.checked_mul(1024)?);
    }
    let (total, available) = (total?, available.or(free)?);
    (total > 0 && available <= total).then_some((total, available))
}
pub fn darwin_ram(total: u64, vm_stat: &str) -> Option<(u64, u64)> {
    if total == 0 || vm_stat.len() > MAX_INPUT {
        return None;
    }
    let page = vm_stat
        .split_once("page size of ")
        .and_then(|(_, s)| s.split_whitespace().next()?.parse::<u64>().ok())
        .unwrap_or(16384);
    let mut pages = 0u64;
    for line in vm_stat.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        if matches!(
            key,
            "Pages free" | "Pages inactive" | "Pages purgeable" | "Pages speculative"
        ) {
            pages = pages.checked_add(value.trim().trim_end_matches('.').parse().ok()?)?;
        }
    }
    Some((
        total,
        if pages > 0 {
            pages.checked_mul(page)?.min(total)
        } else {
            total / 2
        },
    ))
}
pub fn ram_from_pages(page: u64, total: u64, available: Option<u64>) -> Option<(u64, u64)> {
    let total = total.checked_mul(page)?;
    let free = match available {
        Some(n) if n > 0 => n.checked_mul(page)?,
        _ => total / 2,
    };
    (total > 0 && free <= total).then_some((total, free))
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NvidiaSample {
    pub total_bytes: u64,
    pub free_bytes: u64,
    pub used_bytes: u64,
    pub gpu_name: String,
    pub gpu_pci_id: Option<u32>,
    pub gpu_util_percent: u8,
}
pub fn parse_nvidia_query(text: &str) -> Option<NvidiaSample> {
    if text.len() > MAX_INPUT {
        return None;
    }
    let line = text.trim().lines().next()?;
    let mut fields = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                field.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            ',' if !quoted => {
                fields.push(field.trim().to_owned());
                field.clear();
                if fields.len() > 5 {
                    return None;
                }
            }
            _ => field.push(c),
        }
    }
    if quoted || fields.len() != 5 {
        return None;
    }
    fields.push(field.trim().to_owned());
    let raw = fields[3]
        .strip_prefix("0x")
        .or_else(|| fields[3].strip_prefix("0X"))
        .unwrap_or(&fields[3]);
    let sample = NvidiaSample {
        total_bytes: mib(&fields[0])?,
        free_bytes: mib(&fields[1])?,
        gpu_name: fields[2].clone(),
        gpu_pci_id: u32::from_str_radix(raw, 16).ok(),
        used_bytes: mib(&fields[4])?,
        gpu_util_percent: fields[5].parse().ok()?,
    };
    (sample.total_bytes > 0
        && sample.free_bytes <= sample.total_bytes
        && sample.used_bytes <= sample.total_bytes
        && sample.gpu_util_percent <= 100)
        .then_some(sample)
}
pub fn engine_device_pool(text: &str) -> Option<u64> {
    if text.len() > MAX_INPUT {
        return None;
    }
    text.lines().find_map(|line| {
        let (id, body) = line.split_once("CUDA")?.1.split_once(':')?;
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let values = body
            .trim_end()
            .strip_suffix("MiB free)")?
            .rsplit_once('(')?
            .1;
        let (total, free) = values.split_once("MiB,")?;
        let total = mib(total)?;
        (total > 0 && mib(free)? <= total).then_some(total)
    })
}
pub fn unified_pool_bytes(
    smi_total: u64,
    ram_total: u64,
    view: Option<(u64, Option<bool>)>,
) -> Option<u64> {
    let (pool, integrated) = view?;
    let shared = integrated.unwrap_or_else(|| {
        smi_total > 0
            && ram_total > 0
            && pool >= fraction(smi_total, 3, 2)
            && pool >= fraction(ram_total, 3, 4)
    });
    (pool > 0 && shared).then_some(pool)
}
#[derive(Clone, Debug, Default)]
pub struct Adapter {
    pub software: bool,
    pub description: String,
    pub vendor_id: u32,
    pub memory_bytes: u64,
}
#[derive(Clone, Default)]
pub struct HostSample {
    pub platform: String,
    pub backend: String,
    pub gpu_class: String,
    pub ram_total: u64,
    pub ram_available: u64,
    pub nvidia: Option<NvidiaSample>,
    pub driver_pool: Option<(u64, Option<bool>)>,
    pub accelerator: Option<Value>,
    pub adapters: Vec<Adapter>,
    pub pagefile_total: u64,
    pub pagefile_available: u64,
}
impl HostSample {
    fn igpu_bytes(&self, device: Option<&Value>) -> Option<u64> {
        if self.adapters.len() > 256
            || device.is_none() && !matches!(self.backend.as_str(), "hip" | "vulkan")
        {
            return None;
        }
        let name = device.and_then(|v| v["description"].as_str());
        let mut choices: Vec<_> = self
            .adapters
            .iter()
            .filter(|a| !a.software && Some(a.description.as_str()) == name)
            .collect();
        if choices.is_empty() {
            choices = self
                .adapters
                .iter()
                .filter(|a| !a.software && a.vendor_id != 0x10de)
                .collect()
        }
        match choices.as_slice() {
            [one] if one.memory_bytes > 0 => Some(one.memory_bytes),
            _ => None,
        }
    }
}
/// Per-engine cache. A failed probe can be retried after one minute.
#[derive(Default)]
#[allow(clippy::type_complexity)]
pub struct ProbeCache {
    accelerator: Option<(PathBuf, String, Instant, Option<Value>)>,
    nvidia: Option<(Instant, Option<NvidiaSample>)>,
    pool: Option<(Instant, Option<(u64, Option<bool>)>)>,
}
impl ProbeCache {
    pub fn accelerator_device(
        &mut self,
        host: &mut impl DeviceProbe,
        engine: &Path,
        backend: &str,
        windows: bool,
        fresh: bool,
    ) -> Option<Value> {
        if !matches!(backend, "vulkan" | "hip") || !engine.is_absolute() {
            return None;
        }
        if let Some((exe, kind, stamp, value)) = &self.accelerator {
            if !fresh
                && engine == exe.as_path()
                && backend == kind.as_str()
                && (value.is_some() || stamp.elapsed() < Duration::from_secs(60))
            {
                return value.clone();
            }
        }
        let devices = devices::probe_devices(host, engine.parent()?, backend, windows);
        let value = devices.into_iter().max_by_key(|d| {
            (
                d["type"] == GGML_DEVICE_GPU,
                d["total"].as_u64().unwrap_or_default(),
            )
        });
        self.accelerator = Some((engine.into(), backend.into(), Instant::now(), value.clone()));
        value
    }
    pub fn nvidia_sample(&mut self, read: impl FnOnce() -> Option<String>) -> Option<NvidiaSample> {
        if let Some((stamp, sample)) = &self.nvidia {
            if stamp.elapsed() < Duration::from_secs(4) {
                return sample.clone();
            }
        }
        let data = read().as_deref().and_then(parse_nvidia_query);
        self.nvidia = Some((Instant::now(), data.clone()));
        data
    }
    pub fn device_pool_view(
        &mut self,
        read: impl FnOnce() -> Option<(u64, Option<bool>)>,
    ) -> Option<(u64, Option<bool>)> {
        if let Some((stamp, pool)) = self.pool {
            if pool.is_some() || stamp.elapsed() < Duration::from_secs(60) {
                return pool;
            }
        }
        let view = read().filter(|(n, _)| *n > 0);
        self.pool = Some((Instant::now(), view));
        view
    }
}
pub fn windows_commit_room(sample: &HostSample, own_bytes: u64) -> Option<u64> {
    if sample.pagefile_total == 0 || sample.pagefile_available > sample.pagefile_total {
        return None;
    }
    Some(
        sample
            .pagefile_available
            .saturating_add(own_bytes)
            .saturating_sub(margin(sample.ram_total)),
    )
}
pub fn model_commit_bytes(model_bytes: u64) -> u64 {
    fraction(model_bytes, 5, 4)
}
pub fn prompt_cache_bytes(
    live: Option<&HardwareBudget>,
    model_bytes: u64,
    residents: u64,
) -> Option<u64> {
    let room = live?.commit_room_bytes?;
    if model_bytes == 0 {
        return None;
    }
    let n = residents.max(1);
    let cache =
        (room.saturating_sub(n.saturating_mul(model_commit_bytes(model_bytes))) / n).min(CACHE_MAX);
    Some(if cache >= CACHE_MIN { cache } else { 0 })
}
pub fn usable_beside_prompt_cache(live: &HardwareBudget, residents: u64) -> u64 {
    let Some(room) = live.commit_room_bytes else {
        return live.usable_vram_bytes;
    };
    fraction((room / residents.max(1)).saturating_sub(CACHE_MIN), 4, 5).min(live.usable_vram_bytes)
}
pub fn probe_budget(s: &HostSample, planning: bool) -> HardwareBudget {
    let cpu = s.backend == "cpu";
    let nvidia = s
        .nvidia
        .as_ref()
        .filter(|n| !cpu && n.total_bytes > 0 && n.free_bytes <= n.total_bytes);
    let mut b = HardwareBudget {
        platform: s.platform.clone(),
        ..Default::default()
    };
    let ram = if planning {
        s.ram_total
    } else {
        s.ram_available.min(s.ram_total)
    };
    if let Some(gpu) = nvidia {
        b.gpu_name = gpu.gpu_name.clone();
        b.gpu_pci_id = gpu.gpu_pci_id;
    }
    if let Some(pool) = unified_pool_bytes(
        nvidia.map_or(0, |v| v.total_bytes),
        s.ram_total,
        s.driver_pool,
    )
    .filter(|_| !cpu)
    {
        let base = if planning {
            pool
        } else {
            pool.min(ram.saturating_add(nvidia.map_or(0, |g| g.free_bytes)))
        };
        b.uma = true;
        b.total_device_bytes = pool;
        b.usable_vram_bytes = fraction(base, 4, 5);
    } else if let Some(gpu) = nvidia {
        let total = gpu.total_bytes;
        b.total_device_bytes = total;
        b.ram_available_bytes = ram;
        b.usable_vram_bytes =
            (if planning { total } else { gpu.free_bytes }).saturating_sub(margin(total));
    } else {
        let device = s.accelerator.as_ref().filter(|_| !cpu);
        if let Some(gpu) = device.filter(|g| g["type"] == GGML_DEVICE_GPU) {
            let total = gpu["total"].as_u64().unwrap_or_default();
            b.total_device_bytes = total;
            b.usable_vram_bytes = total.saturating_sub(margin(total));
            b.ram_available_bytes = ram;
            b.gpu_name = gpu["description"].as_str().unwrap_or_default().to_owned();
        } else {
            let pool = s.igpu_bytes(device).unwrap_or(s.ram_total).min(s.ram_total);
            b.uma = true;
            b.cpu_engine = cpu;
            b.total_device_bytes = pool;
            b.usable_vram_bytes = fraction(pool.min(ram), 4, 5);
            b.lazy_reads = cpu || !matches!(s.gpu_class.as_str(), "amd" | "intel");
        }
    }
    b
}
pub fn launch_budget(
    capacity: &HardwareBudget,
    s: &HostSample,
    own_bytes: u64,
) -> Option<HardwareBudget> {
    let mut b = capacity.clone();
    let usable = if b.uma {
        let room = windows_commit_room(s, model_commit_bytes(own_bytes))?;
        b.commit_room_bytes = Some(room);
        fraction(room, 4, 5)
    } else {
        let (total, free) = if let Some(n) = &s.nvidia {
            (n.total_bytes, n.free_bytes)
        } else {
            let device = s
                .accelerator
                .as_ref()
                .filter(|d| d["type"] == GGML_DEVICE_GPU)?;
            (device["total"].as_u64()?, device["free"].as_u64()?)
        };
        if total == 0 || free > total {
            return None;
        }
        let others = total.saturating_sub(free).saturating_sub(own_bytes);
        total.saturating_sub(others).saturating_sub(GIB)
    };
    b.usable_vram_bytes = b.usable_vram_bytes.min(usable);
    Some(b)
}
pub const MARGIN_FLOOR: usize = 2 << 30;
pub const MARGIN_FRACTION: f64 = 0.09;
pub const UMA_HEADROOM_FRACTION: f64 = 0.20;
pub const PROMPT_CACHE_MAX: u64 = 8 << 30;
pub const PROMPT_CACHE_MIN: usize = 512 << 20;
pub const POOL_DISAGREEMENT_FACTOR: f64 = 1.5;
pub const POOL_RAM_FRACTION: f64 = 0.75;
pub const POOL_NEGATIVE_TTL_S: f64 = 60.0;
pub const GPU_QUERY_TTL_S: f64 = 4.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Fields {
        mem_free ["MemFree"],
        mem_total ["MemTotal"],
    }
    Section {
        backend || "auto",
    }
}

crate::native::inputs::required! {
    Device {
        description,
        free,
        total,
        type_field ["type"],
    }
    Fields {
        mem_available ["MemAvailable"],
    }
    Query {
        free_bytes,
        gpu_name,
        total_bytes,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Fields {
        mem_available ["MemAvailable"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Query {
        gpu_pci_id,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_samples() {
        assert_eq!(
            linux_ram_from_meminfo("MemTotal: 99 kB\nMemAvailable: 2 kB\nMemFree: 1 kB"),
            Some((99 * 1024, 2048))
        );
        assert!(linux_ram_from_meminfo("MemTotal: 2 kB\nMemFree: 3 kB").is_none());
        assert_eq!(
            engine_device_pool("CUDA0: GPU (4096 MiB,  5 MiB free)"),
            Some(4 * GIB)
        );
        let gpu = parse_nvidia_query("8192, 4096, \"GPU, test\", 0x123410de, 4096, 80").unwrap();
        assert_eq!(gpu.gpu_name, "GPU, test");
        let mut sample = HostSample {
            nvidia: Some(gpu),
            ram_total: 16 * GIB,
            ram_available: 8 * GIB,
            ..Default::default()
        };
        assert_eq!(probe_budget(&sample, false).usable_vram_bytes, 2 * GIB);
        sample.driver_pool = Some((16 * GIB, None));
        let b = probe_budget(&sample, false);
        assert_eq!(b.ram_available_bytes, 0);
        assert_eq!(b.usable_vram_bytes, 12 * GIB * 4 / 5);
    }
    #[test]
    fn commit_and_cache() {
        let sample = HostSample {
            backend: "cpu".into(),
            ram_total: 32 * GIB,
            pagefile_total: 32 * GIB,
            pagefile_available: 16 * GIB,
            ..Default::default()
        };
        let b = launch_budget(&probe_budget(&sample, true), &sample, 0).unwrap();
        assert_eq!(prompt_cache_bytes(Some(&b), 8 * GIB, 2), Some(0));
        assert_eq!(prompt_cache_bytes(Some(&b), GIB, 1), Some(CACHE_MAX));
        assert!(usable_beside_prompt_cache(&b, 2) < b.usable_vram_bytes);
    }
}
