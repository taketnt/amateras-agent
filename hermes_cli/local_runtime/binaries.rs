//! Explicit package-store boundary. Resolution and discovery never download.
use serde_json::Value;
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

pub const BACKEND_PACKAGES: [(&str, &str); 5] = [
    ("cuda", "llamacpp-cuda"),
    ("vulkan", "llamacpp-vulkan"),
    ("metal", "llamacpp-metal"),
    ("hip", "llamacpp-hip"),
    ("cpu", "llamacpp-cpu"),
];
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Engine {
    pub backend: String,
    pub tag: String,
    pub binary: PathBuf,
}
pub fn runtimes_root(home: &Path) -> PathBuf {
    home.join("runtimes/llamacpp")
}
fn package(backend: &str) -> Result<&'static str, String> {
    BACKEND_PACKAGES
        .iter()
        .find(|(key, _)| *key == backend)
        .map(|(_, v)| *v)
        .ok_or_else(|| format!("unknown backend {backend}"))
}
pub fn select_backend(vendor: Option<&str>, target: &str) -> &'static str {
    if target == "macos" || target.starts_with("darwin-") {
        return "metal";
    }
    let v = vendor.unwrap_or_default().to_ascii_lowercase();
    if v.contains("nvidia") {
        "cuda"
    } else if ["amd", "intel", "radeon", "arc"]
        .iter()
        .any(|s| v.contains(*s))
    {
        "vulkan"
    } else {
        "cpu"
    }
}
pub fn candidates(
    requested: &str,
    vendor: Option<&str>,
    target: &str,
    cuda_incompatible: bool,
) -> Result<Vec<String>, String> {
    if requested != "auto" {
        package(requested)?;
        return Ok(vec![requested.into()]);
    }
    let preferred = select_backend(vendor, target);
    let mut order = vec![preferred.to_owned()];
    if vendor.is_some_and(|v| !v.is_empty()) && preferred != "vulkan" {
        order.push("vulkan".into());
    }
    if preferred != "cpu" {
        order.push("cpu".into());
    }
    if preferred == "cuda" && cuda_incompatible {
        order.rotate_left(1);
    }
    Ok(order)
}
pub struct Legacy {
    pub version: u64,
    pub source: PathBuf,
    pub manifest: Value,
}
pub trait Packages {
    fn target(&self) -> &str;
    fn gpu_vendor(&self) -> Option<&str> {
        None
    }
    fn pinned_cuda_driver_reason(&self) -> Option<String> {
        None
    }
    fn pin(&self, package: &str) -> Option<u64>;
    fn artifact_names(&self, package: &str, version: u64, target: &str) -> Vec<String>;
    fn incompatible_reason(&self, package: &str, target: &str) -> Option<String>;
    /// Return only a verified package-store binary for the current target.
    fn installed_package(&self, package: &str, allow_outdated: bool) -> Option<(u64, PathBuf)>;
    /// Verify source and hashes under the store lock, recheck absence of an
    /// installed package and atomically move+record facts or roll back both.
    fn adopt_verified(
        &mut self,
        _package: &str,
        _item: &Legacy,
        _hashes: &[String],
        _lock_seconds: u64,
    ) -> bool {
        false
    }
    fn approve_install(&mut self, _package: &str, _version: u64) -> bool {
        false
    }
    fn install_pinned(&mut self, _package: &str, _version: u64) -> Result<(), String> {
        Err("installation unavailable".into())
    }
}
pub fn pinned_tag(host: &impl Packages, backend: &str) -> Result<String, String> {
    host.pin(package(backend)?)
        .map(|n| format!("b{n}"))
        .ok_or_else(|| format!("llama.cpp {backend} has no PM version pin"))
}
pub fn unavailable_reason(host: &impl Packages, backend: &str, target: &str) -> Option<String> {
    let pkg = match package(backend) {
        Ok(v) => v,
        Err(e) => return Some(e),
    };
    if let Some(reason) = host.incompatible_reason(pkg, target) {
        return Some(reason);
    }
    if host
        .pin(pkg)
        .is_none_or(|n| host.artifact_names(pkg, n, target).is_empty())
    {
        return Some(format!("{pkg} is not pinned for {target}"));
    }
    None
}
pub fn resolve_backend(
    host: &impl Packages,
    requested: &str,
    gpu: Option<&str>,
    target: Option<&str>,
) -> Result<String, String> {
    let vendor = gpu.or_else(|| {
        if target.is_none() && requested == "auto" {
            host.gpu_vendor()
        } else {
            None
        }
    });
    let platform = target.unwrap_or_else(|| host.target());
    let mut failures = vec![];
    for backend in candidates(
        requested,
        vendor,
        platform,
        platform == host.target() && host.pinned_cuda_driver_reason().is_some(),
    )? {
        match unavailable_reason(host, &backend, platform) {
            Some(reason) => failures.push(reason),
            None => return Ok(backend),
        }
    }
    Err(failures.join("; "))
}
pub fn installed_engine(
    host: &impl Packages,
    backend: &str,
    allow_outdated: bool,
) -> Option<Engine> {
    let order = candidates(
        backend,
        host.gpu_vendor(),
        host.target(),
        host.pinned_cuda_driver_reason().is_some(),
    )
    .ok()?;
    for candidate in order {
        let pkg = package(&candidate).ok()?;
        if let Some((version, binary)) = host.installed_package(pkg, allow_outdated) {
            if !binary.is_absolute() || (!allow_outdated && host.pin(pkg) != Some(version)) {
                continue;
            }
            return Some(Engine {
                backend: candidate,
                tag: format!("b{version}"),
                binary,
            });
        }
    }
    None
}
pub fn missing_engine_hint(host: &impl Packages, config: &Value) -> Option<&'static str> {
    let backend = config["local_runtime"]["backend"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or("auto");
    installed_engine(host,backend,true).is_none().then_some("Local llama.cpp runtime missing. Install the runtime explicitly or switch models with /model.")
}
pub fn legacy_installs(home: &Path, backend: &str) -> Vec<Legacy> {
    let mut found = vec![];
    if package(backend).is_err() {
        return found;
    }
    let root = runtimes_root(home);
    if root.is_symlink() {
        return found;
    }
    for entry in fs::read_dir(root).into_iter().flatten().flatten() {
        if !entry.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let tag = entry.file_name().to_string_lossy().into_owned();
        let Some(version) = tag.strip_prefix('b').and_then(|n| n.parse::<u64>().ok()) else {
            continue;
        };
        let source = entry.path().join(backend);
        let path = source.join("manifest.json");
        if source.is_symlink() || path.is_symlink() || !path.is_file() {
            continue;
        }
        let Ok(raw) = fs::read_to_string(path) else {
            continue;
        };
        let Ok(m) = serde_json::from_str::<Value>(raw.trim_start_matches('\u{feff}')) else {
            continue;
        };
        let verified = m["verified_version"] == true
            || m["verified_version"]
                .as_str()
                .is_some_and(|s| !s.is_empty());
        if m["tag"].as_str() == Some(tag.as_str())
            && m["backend"] == backend
            && verified
            && m["assets"].is_object()
        {
            found.push(Legacy {
                version,
                source,
                manifest: m,
            });
        }
    }
    found.sort_by_key(|item| std::cmp::Reverse(item.version));
    found
}
pub fn legacy_artifacts(names: &[String], assets: &Value) -> Option<Vec<String>> {
    if names.is_empty() {
        return None;
    }
    names
        .iter()
        .map(|name| {
            let sha = assets[name.as_str()].as_str()?;
            (sha.len() == 64
                && sha
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()))
            .then(|| sha.to_owned())
        })
        .collect()
}
pub fn adopt_legacy_engine(
    host: &mut impl Packages,
    home: &Path,
    backend: &str,
    left: &mut HashSet<PathBuf>,
) -> bool {
    let Ok(pkg) = package(backend) else {
        return false;
    };
    if host.installed_package(pkg, true).is_some() {
        return false;
    }
    for item in legacy_installs(home, backend) {
        if left.contains(&item.source) {
            continue;
        }
        let names = host.artifact_names(pkg, item.version, host.target());
        if let Some(hashes) = legacy_artifacts(&names, &item.manifest["assets"]) {
            if host.adopt_verified(pkg, &item, &hashes, 2) {
                return true;
            }
        }
        left.insert(item.source);
    }
    false
}
pub fn ensure_engine(host: &mut impl Packages, requested: &str) -> Result<Engine, String> {
    let resolved = resolve_backend(host, requested, None, None)?;
    let pkg = package(&resolved)?;
    let version = host.pin(pkg).ok_or("missing engine pin")?;
    if !host.approve_install(pkg, version) {
        return Err("engine installation denied".into());
    }
    host.install_pinned(pkg, version)?;
    installed_engine(host, &resolved, false)
        .filter(|e| e.tag == format!("b{version}"))
        .ok_or_else(|| format!("llama.cpp {resolved} install has no usable pinned binary"))
}
crate::hermes_cli::config::readers! {
    Config {
        local_runtime,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    Engine {
        backend,
        tag,
        binary,
    }
}

crate::native::failure::named! {
    BinaryResolutionError: ["RuntimeError", "Exception"],
}

crate::native::patterns::compiled!(SHA256_PATTERN, r#"\A(?:[0-9a-f]{64})\z"#);

crate::native::inputs::fields! {
    @module runtime_inputs;
    Config {
        local_runtime || {},
    }
    Manifest {
        assets,
        backend,
        tag,
        verified_version,
    }
    Section {
        backend || "auto",
    }
}

crate::native::inputs::required! {
    Manifest {
        assets,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Vendor {
        nvidia ["nvidia"],
    }
}

crate::native::inputs::checks! {
    Manifest {
        has_verified_version ["verified_version"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn backend_order() {
        assert_eq!(
            candidates("auto", Some("NVIDIA"), "linux", true).unwrap(),
            vec!["vulkan", "cpu", "cuda"]
        );
        assert_eq!(
            candidates("cuda", None, "linux", true).unwrap(),
            vec!["cuda"]
        );
        assert_eq!(
            candidates("auto", None, "darwin-arm64", false).unwrap(),
            vec!["metal", "cpu"]
        );
        assert!(candidates("other", None, "linux", false).is_err());
    }
    #[test]
    fn required_hashes() {
        let names = ["a".into(), "b".into()];
        let mut v = serde_json::json!({"a":"a".repeat(64),"b":"B".repeat(64)});
        assert!(legacy_artifacts(&names, &v).is_none());
        v["b"] = Value::String("0".repeat(64));
        assert_eq!(legacy_artifacts(&names, &v).unwrap().len(), 2);
    }
}
