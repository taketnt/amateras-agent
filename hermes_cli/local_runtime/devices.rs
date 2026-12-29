use serde_json::{json, Value};
use std::path::{Path, PathBuf};
pub const GGML_DEVICE_GPU: u64 = 1;
pub const GGML_DEVICE_IGPU: u64 = 2;
pub fn libraries(directory: &Path, backend: &str, windows: bool) -> Option<[PathBuf; 3]> {
    if !directory.is_absolute()
        || backend.is_empty()
        || !backend
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
    {
        return None;
    }
    Some(
        [
            "ggml-base".to_owned(),
            "ggml".into(),
            format!("ggml-{backend}"),
        ]
        .map(|n| {
            directory.join(if windows {
                format!("{n}.dll")
            } else {
                format!("lib{n}.so")
            })
        }),
    )
}
/// Load the engine in an isolated child, with no stdin or inherited credentials.
pub trait DeviceProbe {
    fn approved(&self, libraries: &[PathBuf; 3]) -> bool;
    fn isolated_probe(
        &mut self,
        libraries: &[PathBuf; 3],
        max_devices: usize,
        timeout_seconds: u64,
    ) -> Option<Value>;
}
pub fn filter_devices(data: &Value) -> Vec<Value> {
    data.as_array()
        .into_iter()
        .flatten()
        .take(64)
        .filter_map(|d| {
            let kind = d["type"].as_u64()?;
            let total = d["total"].as_u64()?;
            if !matches!(kind, GGML_DEVICE_GPU | GGML_DEVICE_IGPU) || total == 0 {
                return None;
            }
            Some(
                json!({"type":kind,"description":d["description"].as_str()?,"total":total,
            "free":d["free"].as_u64().unwrap_or(0).min(total)}),
            )
        })
        .collect()
}
pub fn probe_devices(
    host: &mut impl DeviceProbe,
    directory: &Path,
    backend: &str,
    windows: bool,
) -> Vec<Value> {
    let Some(libs) = libraries(directory, backend, windows) else {
        return vec![];
    };
    if !host.approved(&libs) {
        return vec![];
    }
    host.isolated_probe(&libs, 64, 20)
        .map(|d| filter_devices(&d))
        .unwrap_or_default()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exclude_cpu_and_invalid_memory() {
        let devices = filter_devices(
            &json!([{"type":0,"total":4,"description":"CPU"},{"type":1,"total":0,"description":"GPU"},
            {"type":2,"total":100,"free":110,"description":"Integrated"}]),
        );
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0]["free"], 100);
    }
}
