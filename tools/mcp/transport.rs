//! Explicit transport boundary. No process launch, HTTP, env inheritance or automatic package lookup.
use super::{errors::validate_remote_mcp_url, models::resolve_tool_timeout};
use serde_json::Value;
use std::{path::Path, time::Duration};

pub const MCP_CONTENT_TYPES: &[&str] = &["application/json", "text/event-stream"];
pub const MIN_HTTP_READ_TIMEOUT: f64 = 300.0;
pub fn content_type_base(value: &str) -> String {
    value
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
}
pub fn is_mcp_response(status: u16, content_type: &str) -> bool {
    (200..300).contains(&status)
        && MCP_CONTENT_TYPES.contains(&content_type_base(content_type).as_str())
}
pub fn resolve_http_read_timeout(config: &Value) -> f64 {
    resolve_tool_timeout(config).max(MIN_HTTP_READ_TIMEOUT)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TransportFailure {
    Authentication,
    Forbidden,
    NotDispatched,
    Timeout,
    Closed,
    Protocol,
    Malformed,
    Cancelled,
    Transport,
    Unavailable,
}
impl TransportFailure {
    pub fn summary(self) -> &'static str {
        match self {
            Self::Authentication => "authentication required",
            Self::Forbidden => "access refused",
            Self::NotDispatched => "request not dispatched",
            Self::Timeout => "MCP timeout",
            Self::Closed => "session closed",
            Self::Protocol => "MCP protocol error",
            Self::Malformed => "invalid response",
            Self::Cancelled => "operation cancelled",
            Self::Transport => "transport failed",
            Self::Unavailable => "endpoint unavailable",
        }
    }
}
pub type TransportResult<T> = Result<T, TransportFailure>;
/// Hosts must enforce deadlines, disable redirects and ambient credentials, and release
/// only their own handles on drop. No unsolicited model calls may be serviced.
pub trait Session: Send {
    fn exchange(&mut self, request: &Value, timeout: Duration) -> TransportResult<Value>;
    fn notify(&mut self, notification: &Value, timeout: Duration) -> TransportResult<()>;
}
pub trait TransportHost {
    type Channel: Session;
    /// Bind only to a previously authorized endpoint. Stdio uses literal argv without a shell.
    fn open(
        &mut self,
        home: &Path,
        server: &str,
        endpoint: &Endpoint,
        timeout: Duration,
    ) -> TransportResult<Self::Channel>;
}
#[derive(Clone, PartialEq, Eq)]
pub enum Endpoint {
    Stdio {
        command: String,
        args: Vec<String>,
    },
    Http {
        url: String,
        sse: bool,
        read_timeout: Duration,
    },
}
impl Endpoint {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Stdio { .. } => "stdio",
            Self::Http { sse: true, .. } => "sse",
            Self::Http { .. } => "http",
        }
    }
    pub fn parse(name: &str, cfg: &Value) -> Result<Self, &'static str> {
        if !valid_name(name) || !cfg.is_object() {
            return Err("invalid MCP server");
        }
        if cfg["ssl_verify"] == false || cfg["verify_ssl"] == false || cfg["insecure"] == true {
            return Err("insecure transport disabled");
        }
        for field in [
            "auth",
            "oauth",
            "headers",
            "env",
            "client_cert",
            "client_key",
            "token",
            "api_key",
            "password",
            "proxy",
            "credentials",
        ] {
            if cfg
                .get(field)
                .is_some_and(|v| !v.is_null() && !v.as_object().is_some_and(|m| m.is_empty()))
            {
                return Err("credential or environment forwarding disabled");
            }
        }
        let mode = cfg
            .get("transport")
            .map(|v| v.as_str().ok_or("invalid transport"))
            .transpose()?;
        match (cfg.get("url"), cfg.get("command")) {
            (Some(v), None) => {
                let url = v
                    .as_str()
                    .filter(|s| literal(s) && !s.contains(['?', '#', '@', '\\']))
                    .ok_or("invalid remote URL")?;
                if !matches!(
                    mode,
                    None | Some("sse" | "http" | "streamable_http" | "streamable-http")
                ) {
                    return Err("unsupported HTTP transport");
                }
                let url = validate_remote_mcp_url(name, url)?;
                let read_timeout = Duration::try_from_secs_f64(resolve_http_read_timeout(cfg))
                    .map_err(|_| "invalid HTTP timeout")?;
                Ok(Self::Http {
                    url,
                    sse: mode == Some("sse"),
                    read_timeout,
                })
            }
            (None, Some(v)) if matches!(mode, None | Some("stdio")) => {
                let command = v
                    .as_str()
                    .filter(|s| !s.trim().is_empty() && literal(s))
                    .ok_or("invalid stdio command")?;
                let mut args = vec![];
                if let Some(raw) = cfg.get("args") {
                    for arg in raw.as_array().ok_or("invalid stdio args")? {
                        let v = arg
                            .as_str()
                            .filter(|s| literal(s) && !secret_text(s))
                            .ok_or("invalid or sensitive stdio arg")?;
                        if args.len() >= 1024 {
                            return Err("stdio args limit");
                        }
                        args.push(v.to_string());
                    }
                }
                if secret_text(command) {
                    return Err("sensitive stdio command");
                }
                Ok(Self::Stdio {
                    command: command.into(),
                    args,
                })
            }
            _ => Err("choose one explicit MCP endpoint"),
        }
    }
}
pub fn valid_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 256
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}
fn literal(s: &str) -> bool {
    s.len()<=16384&&!s.contains(['$','\x60'])&&!s.chars().any(|c|c.is_control()||matches!(c,'\u{200b}'..='\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2060}'..='\u{2069}'|'\u{feff}'))
}
fn secret_text(s: &str) -> bool {
    let lower = s.to_ascii_lowercase().replace('-', "_");
    [
        "authorization",
        "bearer ",
        "password",
        "api_key",
        "apikey",
        "token",
        "secret",
        "private_key",
        "cookie",
        "client_key",
    ]
    .iter()
    .any(|k| lower.contains(*k))
        || (s.contains("://") && s.contains(['@', '?', '#']))
}
pub fn sensitive_arguments(v: &Value) -> bool {
    fn visit(v: &Value, depth: usize) -> bool {
        if depth > 64 {
            return true;
        }
        match v {
            Value::Object(m) => m.iter().any(|(k, v)| {
                (!matches!(
                    k.as_str(),
                    "max_tokens" | "page_token" | "next_page_token" | "max_output_tokens"
                ) && secret_text(k))
                    || visit(v, depth + 1)
            }),
            Value::Array(a) => a.iter().any(|v| visit(v, depth + 1)),
            Value::String(s) => {
                s.to_ascii_lowercase().starts_with("bearer ")
                    || s.contains("-----BEGIN PRIVATE KEY-----")
            }
            _ => false,
        }
    }
    visit(v, 0)
}

pub fn package_spec(
    command: &str,
    args: &[String],
) -> Option<(&'static str, String, Option<String>)> {
    let ecosystem = match command
        .rsplit(['\\', '/'])
        .next()?
        .to_ascii_lowercase()
        .as_str()
    {
        "npx" | "npx.cmd" => "npm",
        "uvx" | "uvx.cmd" | "uvx.exe" | "pipx" | "pipx.exe" => "PyPI",
        _ => return None,
    };
    let mut iter = args.iter();
    let raw = loop {
        let arg = iter.next()?;
        if matches!(arg.as_str(), "--package" | "-p") {
            break iter.next()?.as_str();
        }
        if let Some(pkg) = arg.strip_prefix("--package=") {
            break pkg;
        }
        if !arg.starts_with('-') {
            break arg.as_str();
        }
    };
    let (name, version) = if ecosystem == "npm" {
        raw.rsplit_once('@')
            .filter(|(n, _)| !n.is_empty())
            .map_or((raw, None), |(n, v)| (n, Some(v)))
    } else {
        let (n, v) = raw
            .split_once("==")
            .map_or((raw, None), |(n, v)| (n, Some(v)));
        (n.split('[').next()?, v)
    };
    if name.is_empty() {
        return None;
    }
    Some((
        ecosystem,
        name.into(),
        version
            .filter(|s| !s.is_empty() && *s != "latest")
            .map(str::to_string),
    ))
}
pub fn osv_ttls(pinned: bool, malware: bool, failed: bool) -> (u64, u64) {
    if failed {
        (60, 60)
    } else if malware {
        (86400, 86400)
    } else if pinned {
        (86400, 172800)
    } else {
        (3600, 21600)
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("OSV_CHECK_CACHE_TTL", InputType::Number, None),
        Input::new("OSV_ENDPOINT", InputType::Text, None),
        Input::new("PATH", InputType::Text, None),
        Input::new("PATHEXT", InputType::Text, None),
    ]
};

crate::hermes_cli::config::readers! {
    Config {
        headers,
        env,
        cwd,
        url,
    }
    Cfg {
        command,
        oauth,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct OsvCacheEntry {
        verdict: Option<String>,
        soft_expiry: f64,
        hard_expiry: f64,
        is_error: bool => false,
    }
}

crate::native::failure::named! {
    LiveEndpointUnavailable: ["ConnectionError", "OSError", "Exception"],
}

pub fn matches_safe_env_keys_case_insensitive(value: &str) -> bool {
    matches!(
        value,
        "ALLUSERSPROFILE"
            | "APPDATA"
            | "COMMONPROGRAMFILES"
            | "COMMONPROGRAMFILES(X86)"
            | "COMMONPROGRAMW6432"
            | "COMPUTERNAME"
            | "COMSPEC"
            | "HOMEDRIVE"
            | "HOMEPATH"
            | "LOCALAPPDATA"
            | "NUMBER_OF_PROCESSORS"
            | "OS"
            | "PATHEXT"
            | "PROCESSOR_ARCHITECTURE"
            | "PROGRAMDATA"
            | "PROGRAMFILES"
            | "PROGRAMFILES(X86)"
            | "PROGRAMW6432"
            | "PUBLIC"
            | "SYSTEMDRIVE"
            | "SYSTEMROOT"
            | "TEMP"
            | "TMP"
            | "USERDOMAIN"
            | "USERNAME"
            | "USERPROFILE"
            | "WINDIR"
            | "NODEFAULTCURRENTDIRECTORYINEXEPATH"
    )
}

pub fn matches_safe_env_keys(value: &str) -> bool {
    matches!(
        value,
        "PATH" | "HOME" | "USER" | "LANG" | "LC_ALL" | "TERM" | "SHELL" | "TMPDIR"
    )
}

pub fn lookup_managed_launchers(key: &str) -> Option<&'static str> {
    match key {
        "npx" | "npm" | "node" => Some("npm"),
        "uv" | "uvx" => Some("uv"),
        _ => None,
    }
}

pub const ORDERED_DEPRECATED_TIMING_KNOBS: &[&str] = &["connect_timeout", "keepalive_interval"];

crate::native::patterns::compiled!(ENV_VAR_PATTERN, r#"\$\{([^}]+)\}"#);

crate::native::inputs::fields! {
    Body {
        results,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        entries => {},
        version,
    }
    Entry {
        expiry,
        result,
    }
    Result {
        vulns => [],
    }
}

pub const OSV_TIMEOUT: f64 = 3.0;
pub const OSV_CACHE_MAX_ENTRIES: usize = 256;
pub const OSV_DISK_CACHE_VERSION: usize = 2;
pub const OSV_PINNED_SOFT_TTL_S: f64 = 86400.0;
pub const OSV_PINNED_HARD_TTL_S: f64 = 172800.0;
pub const OSV_UNPINNED_SOFT_TTL_S: f64 = 3600.0;
pub const OSV_UNPINNED_HARD_TTL_S: f64 = 21600.0;
pub const OSV_MALWARE_TTL_S: f64 = 86400.0;
pub const OSV_ERROR_NEGATIVE_TTL_S: f64 = 60.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Config {
        url || "",
    }
}

crate::native::inputs::required! {
    Config {
        command,
        url,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Config {
        url ["url"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        command,
    }
    Config {
        cwd,
        env,
    }
    Proxies {
        all,
    }
}

crate::native::inputs::assign! {
    Kwargs {
        set_event_hooks ["event_hooks"],
    }
    Payload {
        set_version ["version"],
    }
    ResolvedEnv {
        set_path ["PATH"],
    }
}
