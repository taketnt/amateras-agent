use super::super::declaration::valid_endpoint;
use super::{
    base::{Effort, Inspection, Probe, Probeable, Resolver},
    core::{locate_command, Candidate, CheckState, Kind, LookupContext, Observation, Resolution},
    known_dirs,
};
use serde_json::Value;
use std::path::{Path, PathBuf};
#[derive(Clone)]
pub struct AppLocation {
    pub kind: String,
    pub value: String,
    pub file: String,
}
#[derive(Clone)]
pub struct AppDef {
    pub app_id: String,
    pub os_family: String,
    pub presence: String,
    pub locations: Vec<AppLocation>,
    pub version_kind: String,
    pub version_arg: String,
    pub liveness_kind: String,
    pub liveness_path: String,
    pub liveness_pid_key: String,
    pub liveness_url_key: String,
    pub liveness_token_key: String,
    pub endpoint_path: String,
}
pub trait AppHost {
    fn install_dirs(&self, _prefix: &str) -> Vec<String> {
        vec![]
    }
    fn version(&self, _kind: &str, _path: &str, _arg: &str) -> Observation<String> {
        Observation::missing(CheckState::Unavailable, "missing OS version data")
    }
    fn pid_alive(&self, _pid: u32) -> Observation<bool> {
        Observation::missing(CheckState::Unavailable, "no process observation")
    }
    fn observed_status(&self, _endpoint: &str, _deadline: f64) -> Option<u16> {
        None
    }
}
pub struct Local;
impl AppHost for Local {
    fn pid_alive(&self, pid: u32) -> Observation<bool> {
        if cfg!(target_os = "linux") && Path::new("/proc/self").is_dir() {
            return observed(Path::new(&format!("/proc/{pid}")).is_dir());
        }
        Observation::not_checked()
    }
}
fn observed(value: bool) -> Observation<bool> {
    Observation {
        state: if value {
            CheckState::Present
        } else {
            CheckState::Absent
        },
        value: Some(value),
        detail: String::new(),
    }
}
pub fn endpoint_url(raw: &str, path: &str) -> Option<String> {
    if !valid_endpoint(path) || raw.contains('\\') || raw.chars().any(char::is_control) {
        return None;
    }
    let raw = raw.to_ascii_lowercase();
    let (host, port) = raw
        .strip_prefix("http://")?
        .split(['/', '?', '#'])
        .next()?
        .rsplit_once(':')?;
    if !matches!(host, "127.0.0.1" | "localhost" | "[::1]")
        || !port.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let port = port.parse::<u16>().ok()?;
    (port > 0).then(|| format!("http://{host}:{port}{path}"))
}
fn wildcard(pattern: &str, name: &str) -> bool {
    if name.starts_with('.') && !pattern.starts_with('.') {
        return false;
    }
    let Some((first, rest)) = pattern.split_once('*') else {
        return pattern == name;
    };
    let Some(mut tail) = name.strip_prefix(first) else {
        return false;
    };
    let mut parts = rest.split('*');
    let end = parts.next_back().unwrap_or("");
    let Some(prefix) = tail.strip_suffix(end) else {
        return false;
    };
    tail = prefix;
    for part in parts {
        let Some((_, next)) = tail.split_once(part) else {
            return false;
        };
        tail = next;
    }
    true
}
fn order(s: &str) -> Vec<(bool, usize, String)> {
    let mut out = vec![];
    let mut tail = s;
    while !tail.is_empty() {
        let digit = tail.as_bytes()[0].is_ascii_digit();
        let n = tail
            .bytes()
            .take_while(|b| b.is_ascii_digit() == digit)
            .count();
        let item = &tail[..n];
        let item = if digit {
            item.trim_start_matches('0')
        } else {
            item
        };
        out.push((digit, if digit { item.len() } else { 0 }, item.to_owned()));
        tail = &tail[n..];
    }
    out
}
fn paths(pattern: &str) -> Vec<String> {
    if !pattern.contains('*') || !Path::new(pattern).is_absolute() || pattern.contains(['%', '$']) {
        return vec![pattern.into()];
    }
    let mut hits = vec![PathBuf::new()];
    for part in Path::new(pattern).components() {
        let name = part.as_os_str().to_string_lossy();
        if !name.contains('*') {
            for p in &mut hits {
                p.push(part.as_os_str());
            }
            continue;
        }
        let mut next = Vec::new();
        for path in hits {
            if let Ok(dir) = path.read_dir() {
                for entry in dir.flatten() {
                    if wildcard(&name, &entry.file_name().to_string_lossy()) {
                        next.push(entry.path());
                    }
                    if next.len() > 4096 {
                        return vec![];
                    }
                }
            }
        }
        hits = next;
    }
    let mut out: Vec<String> = hits
        .into_iter()
        .filter(|p| p.exists())
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    out.sort_by_cached_key(|p| std::cmp::Reverse(order(p)));
    if out.is_empty() {
        out.push(pattern.into());
    }
    out
}
pub struct AppResolver<'a> {
    pub definition: &'a AppDef,
    pub host: &'a dyn AppHost,
    pub context: &'a LookupContext,
}
impl Resolver for AppResolver<'_> {
    fn name(&self) -> &str {
        &self.definition.app_id
    }
    fn locate(&self, ctx: &LookupContext) -> Resolution {
        let d = self.definition;
        let mut res = Resolution {
            kind: Kind::Missing,
            candidates: vec![],
        };
        for loc in &d.locations {
            let mut source = format!("app:{}:{}", d.app_id, loc.kind);
            if loc.kind == "command" {
                let hit = locate_command(&loc.value, ctx, &[]);
                if !res.found() && hit.found() {
                    res.kind = Kind::PathExecutable;
                }
                for mut c in hit.candidates {
                    c.source = source.clone();
                    res.candidates.push(c);
                }
                continue;
            }
            let candidates = match loc.kind.as_str() {
                "path" => {
                    source = format!("app:{}", d.app_id);
                    paths(&ctx.expand(&loc.value))
                }
                "uninstall_registry" => self
                    .host
                    .install_dirs(&loc.value)
                    .into_iter()
                    .filter(|p| !p.is_empty() && !p.starts_with("\\\\") && !p.starts_with("//"))
                    .map(|d| Path::new(&d).join(&loc.file).to_string_lossy().into_owned())
                    .collect(),
                kind => {
                    let roots = match kind {
                        "flatpak" => known_dirs::flatpak_export_dirs(&d.os_family),
                        "snap" => known_dirs::snap_bin_dirs(&d.os_family),
                        "app_bundle" => known_dirs::mac_application_dirs(&d.os_family),
                        _ => continue,
                    };
                    roots
                        .iter()
                        .map(|r| {
                            Path::new(&ctx.expand(r))
                                .join(&loc.value)
                                .to_string_lossy()
                                .into_owned()
                        })
                        .collect()
                }
            };
            for value in candidates {
                let p = Path::new(&value);
                let present = p.is_absolute()
                    && !value.contains(['%', '$', '*'])
                    && if d.presence == "bundle" {
                        p.join("Contents/Info.plist").is_file()
                    } else {
                        p.is_file()
                    };
                if present && !res.found() {
                    res.kind = Kind::KnownPath;
                }
                res.candidates.push(Candidate {
                    source: source.clone(),
                    value,
                    present,
                });
            }
        }
        res
    }
    fn inspect(&self, res: &Resolution, _: &LookupContext) -> Inspection {
        Inspection {
            version: res
                .command()
                .map_or_else(Observation::not_checked, |p| self.version(p)),
            signer: Observation::not_checked(),
        }
    }
}
impl AppResolver<'_> {
    pub fn version(&self, path: &str) -> Observation<String> {
        let d = self.definition;
        if d.version_kind == "none" {
            Observation::not_checked()
        } else {
            self.host.version(&d.version_kind, path, &d.version_arg)
        }
    }
    pub fn endpoint(&self) -> Option<String> {
        let p = self.probe(
            &Resolution {
                kind: Kind::Missing,
                candidates: vec![],
            },
            Effort::Local,
            0.0,
        );
        if p.running.value == Some(true) {
            p.endpoint.value
        } else {
            None
        }
    }
}
impl Probeable for AppResolver<'_> {
    fn probe(&self, _res: &Resolution, effort: Effort, deadline_s: f64) -> Probe {
        let mut p = Probe {
            running: Observation::not_checked(),
            answering: Observation::not_checked(),
            endpoint: Observation::not_checked(),
        };
        let d = self.definition;
        if d.liveness_kind != "server_json" {
            return p;
        }
        let path = self.context.expand(&d.liveness_path);
        let data = Path::new(&path)
            .metadata()
            .ok()
            .filter(|m| m.is_file() && m.len() <= 1048576 && Path::new(&path).is_absolute())
            .and_then(|_| std::fs::read(&path).ok())
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .filter(Value::is_object);
        let Some(v) = data else {
            p.running = observed(false);
            p.endpoint = Observation::missing(CheckState::Absent, "missing runtime file");
            return p;
        };
        p.running = v[&d.liveness_pid_key]
            .as_u64()
            .filter(|pid| (1..=2147483647).contains(pid))
            .map_or_else(
                || Observation::missing(CheckState::Unavailable, "invalid PID"),
                |pid| self.host.pid_alive(pid as u32),
            );
        let Some(url) = v[&d.liveness_url_key]
            .as_str()
            .and_then(|s| endpoint_url(s, &d.endpoint_path))
        else {
            p.endpoint = Observation::missing(CheckState::Unavailable, "invalid loopback endpoint");
            return p;
        };
        if effort != Effort::Local && p.running.value == Some(true) {
            if let Some(status) = self.host.observed_status(&url, deadline_s.max(0.1)) {
                p.answering = observed(matches!(status, 200 | 401 | 403));
            }
        }
        p.endpoint = Observation::present(url);
        p
    }
}
crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    AppLocation {
        kind,
        value,
        file => "",
    }
}

crate::native::records::record! {
    pub struct Endpoint {
        url: String,
        token: String => "",
    }
}

crate::native::records::record! {
    pub struct Session {
        pid: Option<i64>,
        url: String,
        token: String,
    }
}

pub fn matches_loopback_hosts(value: &str) -> bool {
    matches!(value, "127.0.0.1" | "localhost" | "::1")
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        install_location ["InstallLocation"],
    }
    Info {
        cfbundle_short_version_string ["CFBundleShortVersionString"],
        cfbundle_version ["CFBundleVersion"],
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Values {
        display_name ["DisplayName"] => "",
    }
}

crate::native::inputs::required! {
    Entry {
        display_version ["DisplayVersion"],
        install_location ["InstallLocation"],
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Entry {
        display_version ["DisplayVersion"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Info {
        cfbundleshortversionstring_or_cfbundleversion ["CFBundleShortVersionString", "CFBundleVersion"],
    }
}

crate::native::inputs::checks! {
    Entry {
        has_install_location ["InstallLocation"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_loopback() {
        assert_eq!(
            endpoint_url("http://[::1]:80/x?foo", "/mcp").as_deref(),
            Some("http://[::1]:80/mcp")
        );
        for s in [
            "http://user@localhost:80",
            "http://localhost:0",
            "http://127.0.0.1.example:80",
            "https://localhost:1",
        ] {
            assert!(endpoint_url(s, "/mcp").is_none());
        }
    }
}
