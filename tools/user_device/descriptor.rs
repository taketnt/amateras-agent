use serde_json::Value;
use sha2::{Digest, Sha256};
pub const DEVICE_TOOL_NAMES: [&str; 5] = [
    "terminal",
    "read_file",
    "write_file",
    "patch",
    "search_files",
];
const FINGERPRINT_FIELDS: [&str; 10] = [
    "device_id",
    "os",
    "arch",
    "hostname",
    "username",
    "home",
    "shell",
    "shell_available",
    "cwd",
    "computer_use",
];
pub fn device_fingerprint(descriptor: &Value) -> String {
    if descriptor.as_object().is_none_or(|m| m.is_empty()) {
        return String::new();
    }
    let fields = FINGERPRINT_FIELDS.map(|key| descriptor[key].to_string());
    let data = format!("[{}]", fields.join(", "));
    format!("{:x}", Sha256::digest(data.as_bytes()))[..16].into()
}
pub fn device_tool_names(descriptor: &Value) -> Vec<&'static str> {
    if descriptor.as_object().is_none_or(|m| m.is_empty()) {
        return vec![];
    }
    let mut names = DEVICE_TOOL_NAMES.to_vec();
    if descriptor["computer_use"] == true {
        names.push("computer_use");
    }
    names
}
pub fn remote_device_name(args: &Value) -> Option<&str> {
    args["device"]
        .as_str()
        .map(str::trim)
        .filter(|v| !v.is_empty() && *v != "agent")
}
pub fn os_name(name: &str) -> &str {
    match name.trim().to_ascii_lowercase().as_str() {
        "linux" => "Linux",
        "darwin" | "macos" => "macOS",
        "windows" | "win32" => "Windows",
        s if ["mingw", "msys", "cygwin"]
            .iter()
            .any(|p| s.starts_with(*p)) =>
        {
            "Windows"
        }
        _ => name,
    }
}
pub(super) fn clean(s: &str, limit: usize) -> String {
    s.split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|v| !v.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(limit)
        .collect::<String>()
        .trim()
        .to_owned()
}
pub fn hardware_summary(facts: &Value) -> String {
    let field = |k: &str| clean(facts[k].as_str().unwrap_or_default(), 128);
    let mut parts = vec![
        format!("{} {}", field("os"), field("arch"))
            .trim()
            .to_owned(),
        field("cpu"),
    ];
    for (k, label) in [("cores", "cores"), ("memory_gb", "GB memory")] {
        if let Some(n) = facts[k].as_u64().filter(|v| *v > 0 && *v < 1 << 31) {
            parts.push(format!("{n} {label}"));
        }
    }
    let mut gpu = Vec::<(String, usize)>::new();
    for name in facts["gpus"]
        .as_array()
        .into_iter()
        .flatten()
        .take(16)
        .filter_map(Value::as_str)
        .map(|n| clean(n, 128))
        .filter(|s| !s.is_empty())
    {
        if let Some(row) = gpu.iter_mut().find(|r| r.0 == name) {
            row.1 += 1;
        } else {
            gpu.push((name, 1));
        }
    }
    if !gpu.is_empty() {
        let names = gpu
            .into_iter()
            .map(|(n, c)| if c > 1 { format!("{c}x {n}") } else { n })
            .collect::<Vec<_>>();
        parts.push(format!("GPU: {}", names.join(" + ")));
    }
    parts.retain(|p| !p.is_empty());
    parts.join(", ")
}
pub fn device_summary(d: &Value) -> String {
    let mut facts = d["hardware"].as_object().cloned().unwrap_or_default();
    facts.insert(
        "os".into(),
        os_name(d["os"].as_str().unwrap_or_default()).into(),
    );
    facts.insert("arch".into(), d["arch"].clone());
    hardware_summary(&Value::Object(facts))
}
pub fn agent_host_summary(backend: &str, facts: &Value) -> String {
    let backend = backend.trim().to_ascii_lowercase();
    if backend == "local" || backend.is_empty() {
        hardware_summary(facts)
    } else {
        format!("the {backend} terminal backend")
    }
}
#[derive(Default, Clone)]
pub struct BuildScope(Option<Value>);
impl BuildScope {
    pub fn new(d: &Value) -> Self {
        Self(
            d.as_object()
                .filter(|m| !m.is_empty())
                .map(|m| Value::Object(m.clone())),
        )
    }
    pub fn current_build_device(&self) -> Option<&Value> {
        self.0.as_ref()
    }
    pub fn agent_user_device<'a>(&'a self, agent: &'a Value) -> Option<&'a Value> {
        agent
            .get("user_device")
            .or(self.0.as_ref())
            .filter(|v| v.is_object())
    }
}

crate::native::inputs::fields! {
    Args {
        device,
    }
}
