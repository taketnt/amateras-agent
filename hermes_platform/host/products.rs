use super::facts::{Facts, NvidiaGpu};
pub fn is_nvidia_n1x_pci_id(id: u32) -> bool {
    id & 0xffff == 0x10de && (0x2e00..=0x2e3f).contains(&(id >> 16))
}
pub fn classify_nvidia_platform(
    os: &str,
    arch: &str,
    cpu: &str,
    gpu: &str,
    devices: &[NvidiaGpu],
) -> Option<&'static str> {
    let cpu = cpu.replace('_', " ").to_ascii_uppercase();
    if arch == "arm64"
        && os == "win32"
        && (cpu.contains("N1X")
            || devices
                .iter()
                .any(|d| d.pci_id.is_some_and(is_nvidia_n1x_pci_id)))
    {
        return Some("rtx_spark");
    }
    if arch == "arm64"
        && os.starts_with("linux")
        && ["GB10", "DGX SPARK"].iter().any(|s| {
            cpu.contains(*s)
                || devices
                    .iter()
                    .any(|d| d.name.to_ascii_uppercase().contains(*s))
        })
    {
        return Some("dgx_spark");
    }
    (gpu == "nvidia").then_some("discrete")
}
pub fn nvidia_platform(f: &Facts) -> Option<&'static str> {
    classify_nvidia_platform(
        &f.os_family,
        &f.native_arch,
        &f.cpu_model,
        &f.gpu_class,
        &f.nvidia_gpus,
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn check_chip_and_os() {
        assert!(is_nvidia_n1x_pci_id(0x2e3f10de));
        assert!(!is_nvidia_n1x_pci_id(0x2e4010de));
        assert!(!is_nvidia_n1x_pci_id(0x2e3f1002));
        assert_eq!(
            classify_nvidia_platform("linux", "arm64", "dgx_spark", "unknown", &[]),
            Some("dgx_spark")
        );
        assert_eq!(
            classify_nvidia_platform("linux", "amd64", "GB10", "nvidia", &[]),
            Some("discrete")
        );
    }
}
