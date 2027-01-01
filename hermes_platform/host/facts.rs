//! Machine observations never use environment-provided architecture, CPU or GPU names.
use std::{net::IpAddr, path::Path, sync::OnceLock};
pub fn normalize_arch(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "amd64" | "x86_64" | "x64" => "amd64",
        "aarch64" | "arm64" => "arm64",
        "i386" | "i686" | "x86" => "x86",
        _ => "unknown",
    }
}
pub fn has_interface_address(host: &str, addresses: &[String]) -> bool {
    let Ok(ip) = host.parse::<IpAddr>() else {
        return false;
    };
    addresses
        .iter()
        .any(|s| s.split('%').next().and_then(|a| a.parse::<IpAddr>().ok()) == Some(ip))
}
pub fn os_family() -> &'static str {
    match std::env::consts::OS {
        "windows" => "win32",
        "macos" => "darwin",
        other => other,
    }
}
pub fn machine_name() -> &'static str {
    std::env::consts::ARCH
}
pub fn process_arch() -> &'static str {
    normalize_arch(machine_name())
}
pub fn windows_native_arch(wow64_native: Option<u16>, machine: &str) -> &'static str {
    match wow64_native {
        Some(0x8664) => "amd64",
        Some(0xaa64) => "arm64",
        Some(0x14c) => "x86",
        _ => normalize_arch(machine),
    }
}
pub fn native_arch(
    os: &str,
    machine: &str,
    wow64_native: Option<u16>,
    translated: bool,
) -> &'static str {
    match os {
        "win32" => windows_native_arch(wow64_native, machine),
        "darwin" if translated && normalize_arch(machine) == "amd64" => "arm64",
        _ => normalize_arch(machine),
    }
}
pub fn parse_cpuinfo(text: &str, device_tree_model: &str) -> String {
    for key in ["model name", "hardware"] {
        for line in text
            .lines()
            .filter(|s| s.to_ascii_lowercase().starts_with(key))
        {
            if let Some((_, s)) = line.split_once(':') {
                return s.trim().into();
            }
        }
    }
    device_tree_model
        .replace('\0', "")
        .replace('_', " ")
        .trim()
        .into()
}
pub fn parse_cpuinfo_vendor(text: &str) -> &str {
    let field = |key: &str| {
        text.lines()
            .rev()
            .filter_map(|l| l.split_once(':'))
            .find(|(k, _)| k.trim() == key)
            .map(|(_, v)| v.trim())
            .unwrap_or("")
    };
    let vendor = field("vendor_id");
    if !vendor.is_empty() {
        return vendor;
    }
    match u32::from_str_radix(
        field("CPU implementer")
            .trim_start_matches("0x")
            .trim_start_matches("0X"),
        16,
    )
    .ok()
    {
        Some(0x41) => "ARM",
        Some(0x42) => "Broadcom",
        Some(0x43) => "Cavium",
        Some(0x46) => "Fujitsu",
        Some(0x48) => "HiSilicon",
        Some(0x4e) => "NVIDIA",
        Some(0x50 | 0xc0) => "Ampere",
        Some(0x51) => "Qualcomm",
        Some(0x61) => "Apple",
        Some(0x69) => "Intel",
        Some(0x6d) => "Microsoft",
        _ => "",
    }
}
pub fn parse_meminfo_total(text: &str) -> Option<u64> {
    text.lines()
        .filter(|s| s.starts_with("MemTotal:"))
        .find_map(|s| {
            let n = s.split_whitespace().nth(1)?;
            if !n.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            n.parse::<u64>().ok()?.checked_mul(1024)
        })
}
pub fn classify_gpu_vendors(ids: &[String]) -> &'static str {
    if !ids.is_empty() && ids.iter().all(|v| v.trim().is_empty()) {
        return "unknown";
    }
    for (id, name) in [("10de", "nvidia"), ("1002", "amd"), ("8086", "intel")] {
        if ids
            .iter()
            .any(|v| v.trim().to_ascii_lowercase().trim_start_matches("0x") == id)
        {
            return name;
        }
    }
    "none"
}
pub type DisplayAdapter = (String, String, String);
pub fn parse_windows_display_adapters(rows: &[DisplayAdapter]) -> Vec<DisplayAdapter> {
    rows.iter()
        .filter_map(|(key, id, desc)| {
            let upper = id.to_ascii_uppercase();
            let get = |tag: &str| {
                upper
                    .split_once(tag)
                    .map(|(_, s)| s.chars().take(4).collect::<String>())
                    .unwrap_or_default()
            };
            if upper.contains("VEN_")
                || (id.is_empty() && !key.is_empty() && key.bytes().all(|b| b.is_ascii_digit()))
            {
                Some((get("VEN_"), get("DEV_"), desc.clone()))
            } else {
                None
            }
        })
        .collect()
}
pub fn parse_nvidia_gpu_model(info: &str) -> &str {
    info.lines()
        .find_map(|l| l.strip_prefix("Model:"))
        .unwrap_or("")
        .trim()
}
#[derive(Clone, Default)]
pub struct NvidiaGpu {
    pub name: String,
    pub pci_id: Option<u32>,
}
fn pci_id(device: &str) -> Option<u32> {
    u16::from_str_radix(device.trim().trim_start_matches("0x"), 16)
        .ok()
        .map(|n| (u32::from(n) << 16) | 0x10de)
}
pub fn nvidia_gpus_from_adapters(rows: &[DisplayAdapter]) -> Vec<NvidiaGpu> {
    rows.iter()
        .filter(|(v, _, _)| v.eq_ignore_ascii_case("10de"))
        .map(|(_, device, name)| NvidiaGpu {
            name: name.clone(),
            pci_id: pci_id(device),
        })
        .collect()
}
pub fn interactive_session(
    os: &str,
    session: Option<u32>,
    active_console: Option<u32>,
    window_station: bool,
    user_runtime: bool,
) -> bool {
    match os {
        "win32" => session.is_some_and(|id| {
            id != 0 && ((id != u32::MAX && Some(id) == active_console) || window_station)
        }),
        "linux" => session.is_some_and(|id| id != u32::MAX) && user_runtime,
        _ => true,
    }
}
#[derive(Clone)]
pub struct Facts {
    pub os_family: String,
    pub native_arch: String,
    pub cpu_model: String,
    pub cpu_vendor: String,
    pub ram_total_bytes: Option<u64>,
    pub gpu_class: String,
    pub nvidia_gpus: Vec<NvidiaGpu>,
}
fn names(dir: &str) -> Option<Vec<String>> {
    let mut names: Vec<_> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    names.sort();
    Some(names)
}
fn read(p: &str) -> String {
    std::fs::read_to_string(p).unwrap_or_default()
}
fn collect() -> Facts {
    let mut f = Facts {
        os_family: os_family().into(),
        native_arch: process_arch().into(),
        cpu_model: String::new(),
        cpu_vendor: String::new(),
        ram_total_bytes: None,
        gpu_class: "unknown".into(),
        nvidia_gpus: vec![],
    };
    if os_family() == "darwin" && process_arch() == "arm64" {
        f.gpu_class = "apple_silicon".into();
        f.cpu_vendor = "Apple".into();
    }
    if os_family() != "linux" {
        return f;
    }
    let cpu = read("/proc/cpuinfo");
    f.cpu_model = parse_cpuinfo(&cpu, &read("/proc/device-tree/model"));
    f.cpu_vendor = parse_cpuinfo_vendor(&cpu).into();
    f.ram_total_bytes = parse_meminfo_total(&read("/proc/meminfo"));
    if Path::new("/proc/driver/nvidia/version").exists()
        || Path::new("/usr/lib/wsl/lib/libcuda.so.1").exists()
    {
        f.gpu_class = "nvidia".into();
    } else if let Some(rows) = names("/sys/class/drm") {
        let ids: Vec<_> = rows
            .iter()
            .take(64)
            .filter(|n| n.starts_with("card") && !n.contains('-'))
            .take(16)
            .map(|card| read(&format!("/sys/class/drm/{card}/device/vendor")))
            .collect();
        f.gpu_class = classify_gpu_vendors(&ids).into();
    }
    for bus in names("/proc/driver/nvidia/gpus")
        .unwrap_or_default()
        .into_iter()
        .take(16)
    {
        let info = read(&format!("/proc/driver/nvidia/gpus/{bus}/information"));
        let name = parse_nvidia_gpu_model(&info);
        if !name.is_empty() {
            f.nvidia_gpus.push(NvidiaGpu {
                name: name.into(),
                pci_id: pci_id(&read(&format!("/sys/bus/pci/devices/{bus}/device"))),
            });
        }
    }
    f
}
pub fn local() -> &'static Facts {
    static LOCAL: OnceLock<Facts> = OnceLock::new();
    LOCAL.get_or_init(collect)
}
pub fn lookup_windows_build_arch(key: &str) -> Option<&'static str> {
    match key {
        "win-amd64" => Some("amd64"),
        "win-arm64" => Some("arm64"),
        "win32" => Some("x86"),
        _ => None,
    }
}

pub const GPU_SCAN_LIMIT: usize = 16;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Fields {
        vendor_id,
    }
}

crate::native::inputs::required! {
    Fields {
        vendor_id,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Upper {
        ven_ ["VEN_"],
    }
}

crate::native::inputs::checks! {
    Fields {
        has_vendor_id ["vendor_id"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_over_process() {
        assert_eq!(native_arch("win32", "x64", Some(0xaa64), false), "arm64");
        assert_eq!(native_arch("darwin", "x86_64", None, true), "arm64");
        assert_eq!(parse_cpuinfo_vendor("CPU implementer : 0x4e"), "NVIDIA");
        assert_eq!(parse_meminfo_total("MemTotal: 42 kB"), Some(43008));
        assert_eq!(
            classify_gpu_vendors(&["8086".into(), "0x10DE".into()]),
            "nvidia"
        );
    }
}
