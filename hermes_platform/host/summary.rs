//! Local display only. Account information is opt-in and never read from the environment.
use super::{facts::Facts, products::nvidia_platform, runtime};
use serde_json::{json, Value};
pub fn full_name_from(login: &str, full: &str) -> Option<String> {
    let name = full.split_whitespace().collect::<Vec<_>>().join(" ");
    let lower = name.to_lowercase();
    if !(2..=40).contains(&name.chars().count())
        || matches!(
            lower.as_str(),
            "admin"
                | "administrator"
                | "default"
                | "guest"
                | "me"
                | "owner"
                | "root"
                | "test"
                | "user"
        )
        || lower == login.to_lowercase()
        || name.contains(['_', '@', '/', '\\'])
        || name.chars().any(char::is_numeric)
        || (name == lower && lower != name.to_uppercase())
    {
        return None;
    }
    Some(name)
}
pub fn linux_locale(files: &[&str]) -> Option<String> {
    files
        .iter()
        .flat_map(|s| s.trim_start_matches('\u{feff}').lines())
        .find_map(|s| {
            let lang = s
                .trim()
                .strip_prefix("LANG=")?
                .trim_matches(['\'', '"'])
                .split('.')
                .next()?;
            (!lang.is_empty()).then(|| lang.replace('_', "-"))
        })
}
pub fn os_label(os: &str, release: &str) -> String {
    let label = match os {
        "darwin" => "macOS",
        "win32" => "Windows",
        "linux" => "Linux",
        _ => os,
    };
    format!("{label} {release}").trim().into()
}
pub fn summary(
    f: &Facts,
    release: &str,
    locale: Option<&str>,
    account: Option<(&str, &str)>,
) -> Value {
    let nv = nvidia_platform(f);
    let kind = match (nv, f.os_family.as_str()) {
        (Some("rtx_spark" | "dgx_spark"), _) => "Spark",
        (_, "darwin") => "Mac",
        (_, "win32") => "PC",
        _ => "computer",
    };
    let mut machine = json!({"os_family":f.os_family,"os_release":release,"native_arch":f.native_arch,"cpu_model":f.cpu_model,
        "ram_gb":f.ram_total_bytes.filter(|n|*n>0).map(|n|(n as f64/1073741824.0).round_ties_even() as u64),
        "gpu_class":(f.gpu_class!="unknown").then_some(&f.gpu_class),"vendor":f.cpu_vendor,
        "wsl":runtime::is_wsl(),"container":runtime::is_container()});
    if let Some(map) = machine.as_object_mut() {
        map.retain(|_, v| !v.is_null() && v.as_str() != Some(""));
    }
    json!({"machine":machine,"machine_kind":kind,"has_nvidia_gpu":f.gpu_class=="nvidia","nvidia_platform":nv,
        "locale":locale.filter(|s|!s.is_empty()),"full_name":account.and_then(|(login,name)|full_name_from(login,name))})
}

crate::native::patterns::compiled!(HANDLE_CHARS_PATTERN, r#"[\d_@/\\]"#);
