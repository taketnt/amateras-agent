//! Machine facts from local host snapshots or explicit probe output.
use serde_json::{json, Map, Value};
use std::sync::OnceLock;

pub const DESCRIPTION_MAX: usize = 200;
pub const MARK: &str = "AMATERAS_FACT ";

pub fn normalize_description(v: &Value) -> String {
    clean_text(v, DESCRIPTION_MAX)
}

pub fn clean_text(v: &Value, max: usize) -> String {
    v.as_str()
        .unwrap_or_default()
        .split(|c: char| c.is_whitespace() || c.is_ascii_control())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(max)
        .collect::<String>()
        .trim()
        .to_owned()
}

pub fn normalize_facts(raw: &Value) -> Map<String, Value> {
    let mut out = Map::new();
    for key in ["os", "arch", "hostname", "username", "home", "cpu"] {
        let text = clean_text(&raw[key], 128);
        if !text.is_empty() {
            out.insert(key.into(), Value::String(text));
        }
    }
    for key in ["cores", "memory_gb"] {
        if let Some(n @ 1..=2147483647) = raw[key].as_u64() {
            out.insert(key.into(), json!(n));
        }
    }
    if let Some(gpus) = raw["gpus"].as_array() {
        let names: Vec<_> = gpus
            .iter()
            .take(16)
            .map(|v| clean_text(v, 128))
            .filter(|s| !s.is_empty())
            .collect();
        if !names.is_empty() {
            out.insert("gpus".into(), json!(names));
        }
    }
    out
}

pub fn split_probe_output(stdout: &str) -> (Vec<String>, Vec<String>) {
    let mut other = Vec::new();
    let mut facts = Vec::new();
    for line in stdout.lines().map(str::trim) {
        match line.strip_prefix(MARK) {
            Some(s) => facts.push(s.to_owned()),
            None => other.push(line.to_owned()),
        }
    }
    (other, facts)
}

pub fn os_name(raw: &str) -> &str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "linux" => "Linux",
        "darwin" | "macos" => "macOS",
        "windows" | "win32" => "Windows",
        s if ["mingw", "msys", "cygwin"]
            .iter()
            .any(|p| s.starts_with(*p)) =>
        {
            "Windows"
        }
        _ => raw,
    }
}

fn arch_name(raw: &str) -> &str {
    match raw {
        "aarch64" => "arm64",
        "x86_64" | "amd64" => "x64",
        _ => raw,
    }
}

fn rounded(raw: &str, unit: u64) -> Option<u64> {
    if !raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n = raw.parse::<u64>().ok()?;
    let q = n / unit;
    let r = n % unit;
    Some(q + u64::from(r > unit / 2 || (r == unit / 2 && q % 2 == 1)))
}

fn gpu_text(raw: &str) -> String {
    let Some((name, memory)) = raw.rsplit_once(", ").filter(|(n, _)| !n.is_empty()) else {
        return raw.to_owned();
    };
    match rounded(memory, 1024) {
        Some(n) => format!("{name} ({n} GB)"),
        None => format!("{name} (shared memory)"),
    }
}

pub fn parse_facts(os: &str, arch: &str, hostname: &str, lines: &[String]) -> Value {
    let mut raw = json!({"os":os_name(os),"arch":arch_name(arch),"hostname":hostname});
    let mut gpus = Vec::new();
    for line in lines {
        let (key, value) = line.split_once('=').unwrap_or((line.as_str(), ""));
        match key {
            "gpu" => gpus.push(gpu_text(value)),
            "memory_kb" => raw["memory_gb"] = json!(rounded(value, 1 << 20)),
            "cores" => {
                raw["cores"] = json!(value
                    .bytes()
                    .all(|b| b.is_ascii_digit())
                    .then(|| value.parse::<u64>().ok())
                    .flatten())
            }
            "os" | "arch" | "hostname" | "username" | "home" | "cpu" => raw[key] = json!(value),
            _ => {}
        }
    }
    raw["gpus"] = json!(gpus);
    Value::Object(normalize_facts(&raw))
}

/// The caller owns one cache per process. The authorized host supplies the
/// native snapshot or parsed probe result without invoking a remote shell.
pub fn this_host_facts(cache: &OnceLock<Value>, probe: impl FnOnce() -> Option<Value>) -> &Value {
    cache.get_or_init(|| {
        let mut raw = probe()
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({}));
        let os = os_name(raw["os"].as_str().unwrap_or(std::env::consts::OS)).to_owned();
        let arch = arch_name(raw["arch"].as_str().unwrap_or(std::env::consts::ARCH)).to_owned();
        raw["os"] = json!(os);
        raw["arch"] = json!(arch);
        Value::Object(normalize_facts(&raw))
    })
}

pub fn hardware_summary(facts: &Value) -> String {
    let known = Value::Object(normalize_facts(facts));
    let mut parts = Vec::new();
    let system = ["os", "arch"]
        .iter()
        .filter_map(|k| known[*k].as_str())
        .collect::<Vec<_>>()
        .join(" ");
    if !system.is_empty() {
        parts.push(system);
    }
    if let Some(cpu) = known["cpu"].as_str() {
        parts.push(cpu.to_owned());
    }
    for (key, unit) in [("cores", "cores"), ("memory_gb", "GB memory")] {
        if let Some(n) = known[key].as_u64() {
            parts.push(format!("{n} {unit}"));
        }
    }
    if let Some(gpus) = known["gpus"].as_array() {
        let mut counted = Vec::new();
        for (i, gpu) in gpus.iter().enumerate() {
            if gpus[..i].contains(gpu) {
                continue;
            }
            let name = gpu.as_str().unwrap_or_default();
            let count = gpus.iter().filter(|g| *g == gpu).count();
            counted.push(if count > 1 {
                format!("{count}x {name}")
            } else {
                name.to_owned()
            });
        }
        parts.push(format!("GPU: {}", counted.join(" + ")));
    }
    parts.join(", ")
}

crate::native::patterns::compiled!(BLANKS_PATTERN, r#"[\s\x00-\x1f\x7f]+"#);

pub const TEXT_MAX: usize = 128;
pub const GPUS_MAX: usize = 16;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Raw {
        gpus,
    }
}

crate::native::inputs::required! {
    Known {
        cores,
        memory_gb,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Known {
        cores ["cores"],
        memory_gb ["memory_gb"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Known {
        cpu => "",
        gpus || [],
    }
}

crate::native::inputs::assign! {
    Out {
        set_gpus ["gpus"],
    }
    Raw {
        set_memory_gb ["memory_gb"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixed_probe_output_and_summary() {
        let (other, lines) = split_probe_output("ok\nAMATERAS_FACT cores=8\nAMATERAS_FACT memory_kb=2621440\nAMATERAS_FACT gpu=A, 1536\nAMATERAS_FACT gpu=A, 1536");
        assert_eq!(other, ["ok"]);
        let facts = parse_facts("Darwin", "aarch64", "host", &lines);
        assert_eq!(
            hardware_summary(&facts),
            "macOS arm64, 8 cores, 2 GB memory, GPU: 2x A (2 GB)"
        );
        assert_eq!(gpu_text("B, N/A"), "B (shared memory)");
    }

    #[test]
    fn cache_is_scoped_and_untrusted_fields_are_removed() {
        let cache = OnceLock::new();
        let first = this_host_facts(&cache, || {
            Some(json!({"cores":false,"user_key":"omit","os":"msys"}))
        });
        assert_eq!(first["os"], "Windows");
        assert!(first["cores"].is_null() && first["user_key"].is_null());
        assert_eq!(first, this_host_facts(&cache, || panic!()));
    }
}
