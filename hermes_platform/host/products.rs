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
    let cpu = cpu.replace('_', " ").to_uppercase();
    if arch == "arm64"
        && os == "win32"
        && (cpu.contains("N1X")
            || devices
                .iter()
                .any(|d| d.pci_id.is_some_and(is_nvidia_n1x_pci_id)))
    {
        return Some("rtx_spark");
    }
    if arch == "arm64" && os.starts_with("linux") {
        let names = devices
            .iter()
            .map(|d| d.name.as_str())
            .collect::<Vec<_>>()
            .join(" ")
            .to_uppercase();
        if ["GB10", "DGX SPARK"]
            .iter()
            .any(|s| cpu.contains(*s) || names.contains(*s))
        {
            return Some("dgx_spark");
        }
    }
    (gpu == "nvidia").then_some("discrete")
}
/// Classify the current machine using the same observations as the host summary.
pub fn local_nvidia_platform() -> Option<&'static str> {
    nvidia_platform(super::facts::local())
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
    fn classify_from_adapter_names_and_pci_boundaries() {
        let mut facts = super::super::facts::local().clone();
        assert_eq!(local_nvidia_platform(), nvidia_platform(&facts));
        facts.os_family = "linux-gnu".into();
        facts.native_arch = "arm64".into();
        facts.cpu_model.clear();
        facts.gpu_class = "unknown".into();
        facts.nvidia_gpus = ["dgx", "spark"]
            .map(|name| NvidiaGpu {
                name: name.into(),
                pci_id: None,
            })
            .into();
        assert_eq!(nvidia_platform(&facts), Some("dgx_spark"));
        facts.os_family = "win32".into();
        assert_eq!(nvidia_platform(&facts), None);
        facts.nvidia_gpus[0].pci_id = Some(0x2e0010de);
        assert_eq!(nvidia_platform(&facts), Some("rtx_spark"));
        assert!(!is_nvidia_n1x_pci_id(0x2dff10de));
    }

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
