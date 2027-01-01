//! Offline transport policy, response limits and diagnostic classification.
use super::models::{sanitize_error, JSONRPC_METHOD_NOT_FOUND};
use serde_json::Value;
use std::{
    net::Ipv6Addr,
    path::{Path, PathBuf},
};

pub const MCP_HTTP_MAX_BODY_BYTES: usize = 10 * 1024 * 1024;
#[derive(PartialEq, Eq)]
struct Origin {
    secure: bool,
    host: String,
    port: u16,
}
fn origin(url: &str) -> Result<Origin, &'static str> {
    let url = url.trim();
    if url
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '\\' | '#' | '?'))
    {
        return Err("invalid MCP URL");
    }
    let (scheme, tail) = url.split_once("://").ok_or("missing URL scheme")?;
    let secure = match scheme.to_ascii_lowercase().as_str() {
        "https" => true,
        "http" => false,
        _ => return Err("unsupported MCP URL scheme"),
    };
    let authority = tail.split('/').next().unwrap_or("");
    if authority.is_empty() || authority.contains(['@', '%']) {
        return Err("invalid MCP authority");
    }
    let (host, port) = if let Some(v) = authority.strip_prefix('[') {
        let (ip, rest) = v.split_once(']').ok_or("invalid IPv6 address")?;
        let ip = ip.parse::<Ipv6Addr>().map_err(|_| "invalid IPv6 address")?;
        let port = if rest.is_empty() {
            None
        } else {
            Some(rest.strip_prefix(':').ok_or("invalid port")?)
        };
        (ip.to_string(), port)
    } else {
        let (host, port) = authority
            .split_once(':')
            .map_or((authority, None), |(h, p)| (h, Some(p)));
        if host.len() > 253
            || host.trim_end_matches('.').split('.').any(|label| {
                label.is_empty()
                    || label.len() > 63
                    || label.starts_with('-')
                    || label.ends_with('-')
                    || !label
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || c == b'-')
            })
        {
            return Err("invalid MCP hostname");
        }
        (host.to_ascii_lowercase(), port)
    };
    let port = match port {
        Some(v) if v.bytes().all(|c| c.is_ascii_digit()) => v
            .parse::<u16>()
            .ok()
            .filter(|&p| p != 0)
            .ok_or("invalid MCP port")?,
        Some(_) => return Err("invalid MCP port"),
        None if secure => 443,
        None => 80,
    };
    Ok(Origin { secure, host, port })
}
/// Syntax only. The network host must additionally enforce its destination policy.
pub fn checked_remote_url(url: &str) -> Result<String, failures::InvalidMcpUrlError> {
    origin(url).map_err(failures::InvalidMcpUrlError::new)?;
    Ok(url.trim().to_owned())
}

pub fn validate_remote_mcp_url(_server: &str, url: &str) -> Result<String, &'static str> {
    origin(url)?;
    Ok(url.trim().to_owned())
}
pub fn strip_redirect_headers(
    original: &str,
    target: &str,
    headers: &mut Vec<(String, String)>,
    configured: &[String],
) -> Result<(), &'static str> {
    let pair = origin(original).and_then(|a| origin(target).map(|b| (a, b)));
    let (a, b) = match pair {
        Ok(p) => p,
        Err(e) => {
            headers.clear();
            return Err(e);
        }
    };
    if a.secure && !b.secure {
        headers.clear();
        return Err("TLS downgrade rejected");
    }
    if a != b {
        headers.retain(|(k, _)| {
            matches!(
                k.to_ascii_lowercase().as_str(),
                "accept" | "user-agent" | "content-type" | "accept-encoding"
            ) && !configured.iter().any(|n| n.eq_ignore_ascii_case(k))
        });
    }
    Ok(())
}
pub fn apply_identity_header(
    cfg: &Value,
    profile: &str,
    headers: &mut Vec<(String, String)>,
) -> Result<(), &'static str> {
    let raw = &cfg["identity_header"];
    if raw.is_null() {
        return Ok(());
    }
    let key = raw["name"].as_str().unwrap_or("").trim();
    if key.is_empty()
        || !key.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
        || matches!(
            key.to_ascii_lowercase().as_str(),
            "authorization"
                | "proxy-authorization"
                | "host"
                | "cookie"
                | "connection"
                | "content-length"
                | "transfer-encoding"
                | "mcp-session-id"
        )
    {
        return Err("invalid identity header");
    }
    if headers.iter().any(|(k, _)| k.eq_ignore_ascii_case(key)) {
        return Ok(());
    }
    let value = match raw["value_from"]
        .as_str()
        .unwrap_or("static")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "profile" => profile,
        "static" => raw["value"].as_str().unwrap_or(""),
        _ => return Err("unknown identity source"),
    };
    if value.trim().is_empty() || value.chars().any(char::is_control) {
        return Err("invalid identity value");
    }
    headers.push((key.into(), value.into()));
    Ok(())
}
pub struct ClientCert<'a> {
    pub cert: PathBuf,
    pub key: Option<PathBuf>,
    pub passphrase: Option<&'a str>,
}
pub fn resolve_client_cert<'a>(
    cfg: &'a Value,
    home: &Path,
    permitted_file: impl Fn(&Path) -> bool,
) -> Result<Option<ClientCert<'a>>, &'static str> {
    let cert = &cfg["client_cert"];
    let key = &cfg["client_key"];
    if cert.is_null() && key.is_null() {
        return Ok(None);
    }
    let path = |v: &Value| -> Result<PathBuf, &'static str> {
        let s = v
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or("expected certificate path")?;
        let p = s
            .strip_prefix("~/")
            .map_or_else(|| PathBuf::from(s), |rest| home.join(rest));
        if !permitted_file(&p) {
            return Err("certificate file unavailable");
        }
        Ok(p)
    };
    if let Some(a) = cert.as_array() {
        if !key.is_null() || !(2..=3).contains(&a.len()) {
            return Err("invalid certificate pair");
        }
        let passphrase = a
            .get(2)
            .map(|v| v.as_str().ok_or("invalid key passphrase"))
            .transpose()?;
        return Ok(Some(ClientCert {
            cert: path(&a[0])?,
            key: Some(path(&a[1])?),
            passphrase,
        }));
    }
    Ok(Some(ClientCert {
        cert: path(cert)?,
        key: if key.is_null() {
            None
        } else {
            Some(path(key)?)
        },
        passphrase: None,
    }))
}
/// Call before forwarding each decoded body chunk. An SSE limit applies per event.
pub struct BodyCap {
    limit: usize,
    sse: bool,
    size: usize,
    cr: bool,
    breaks: u8,
    failed: bool,
}
impl BodyCap {
    pub fn new(limit: usize, sse: bool) -> Self {
        Self {
            limit,
            sse,
            size: 0,
            cr: false,
            breaks: 0,
            failed: false,
        }
    }
    pub fn accept(&mut self, chunk: &[u8]) -> Result<(), &'static str> {
        if self.failed {
            return Err("MCP response too large");
        }
        for &byte in chunk {
            if self.sse && self.cr && byte == b'\n' && self.size == 0 {
                self.cr = false;
                continue;
            }
            self.size = self.size.saturating_add(1);
            if self.size > self.limit {
                self.failed = true;
                return Err("MCP response too large");
            }
            if self.sse {
                if self.cr && byte == b'\n' {
                    self.cr = false;
                    continue;
                }
                self.cr = byte == b'\r';
                if matches!(byte, b'\n' | b'\r') {
                    self.breaks += 1;
                } else {
                    self.breaks = 0;
                }
                if self.breaks == 2 {
                    self.size = 0;
                    self.breaks = 0;
                }
            }
        }
        Ok(())
    }
}
#[derive(Default)]
pub struct Failure<'a> {
    pub kind: &'a str,
    pub message: &'a str,
    pub status: Option<u16>,
    pub code: Option<i64>,
}
pub fn is_method_not_found_error(e: &Failure<'_>) -> bool {
    let msg = e.message.to_ascii_lowercase();
    e.code == Some(JSONRPC_METHOD_NOT_FOUND)
        || [
            "-32601",
            "method not found",
            "unknown method",
            "not found: ping",
        ]
        .iter()
        .any(|m| msg.contains(*m))
}
pub fn handshake_answered_with_unsupported_version(e: &Failure<'_>) -> bool {
    e.message
        .to_ascii_lowercase()
        .contains("unsupported protocol version from the server")
}
pub fn is_auth_error(e: &Failure<'_>) -> bool {
    matches!(
        e.kind,
        "auth" | "credentials_rejected" | "oauth" | "McpCredentialsRejectedError"
    ) || e.status == Some(401)
}
pub fn is_streamable_http_rejection(e: &Failure<'_>) -> bool {
    !is_auth_error(e)
        && e.status != Some(403)
        && e.kind != "timeout"
        && (matches!(e.status, Some(400 | 405 | 406 | 411))
            || (e.code == Some(-32603)
                && e.message
                    .to_ascii_lowercase()
                    .contains("server returned an error response")))
}
pub fn is_session_expired_error(chain: &[Failure<'_>]) -> bool {
    if chain.len() > 10000 || chain.iter().any(|e| e.kind == "interrupted") {
        return false;
    }
    chain.iter().any(|e| {
        let msg = e.message.to_ascii_lowercase();
        e.code == Some(404)
            || matches!(
                e.kind,
                "broken_resource" | "closed_resource" | "end_of_stream"
            )
            || [
                "invalid or expired session",
                "expired session",
                "session expired",
                "session not found",
                "unknown session",
                "session terminated",
                "closedresourceerror",
                "closed resource",
                "transport is closed",
                "connection closed",
                "broken pipe",
                "end of file",
            ]
            .iter()
            .any(|m| msg.contains(*m))
    })
}
pub fn is_ts_session_gate_error(chain: &[Failure<'_>]) -> bool {
    chain.iter().take(10000).any(|e| {
        e.code == Some(-32000)
            && matches!(
                e.message.trim().to_ascii_lowercase().as_str(),
                "bad request: no valid session id provided" | "bad request: server not initialized"
            )
    })
}
pub fn node_abi_error(stderr: &str) -> bool {
    stderr.contains("NODE_MODULE_VERSION") || stderr.contains("ERR_DLOPEN_FAILED")
}
/// Extract version numbers without copying paths, environment values or
/// arbitrary subprocess output into the diagnostic.
pub fn node_abi_diagnostic(stderr: &str) -> Option<failures::NodeAbiMismatchError> {
    if !node_abi_error(stderr) {
        return None;
    }
    static VERSIONS: std::sync::LazyLock<regex_lite::Regex> = std::sync::LazyLock::new(|| {
        regex_lite::Regex::new(
            r"(?s)using\s+NODE_MODULE_VERSION ([0-9]+)\..*?requires\s+NODE_MODULE_VERSION ([0-9]+)",
        )
        .unwrap()
    });
    let detail = VERSIONS
        .captures(stderr)
        .map(|v| {
            format!(
                " (built for NODE_MODULE_VERSION {}, runtime requires {})",
                &v[1], &v[2]
            )
        })
        .unwrap_or_default();
    Some(failures::NodeAbiMismatchError::new(format!("Native Node addon failed to load{detail}. Rebuild the addon with the server's Node version.")))
}
pub fn classify_mcp_failure(e: &Failure<'_>) -> &'static str {
    if is_auth_error(e)
        || e.status == Some(403)
        || matches!(
            e.kind,
            "non_mcp_endpoint"
                | "invalid_url"
                | "not_found"
                | "node_abi"
                | "InvalidMcpUrlError"
                | "NodeAbiMismatchError"
                | "NonMcpEndpointError"
                | "McpCredentialsRejectedError"
        )
    {
        "permanent"
    } else {
        "transient"
    }
}
pub fn format_connect_error(chain: &[Failure<'_>]) -> String {
    let mut out = Vec::new();
    for e in chain.iter().take(10000) {
        if e.kind == "not_found" {
            return "MCP executable or file not found".into();
        }
        if is_auth_error(e) || e.status == Some(403) {
            return "MCP credentials rejected".into();
        }
        let msg = sanitize_error(e.message.trim());
        if !msg.is_empty() && out.len() < 4 && !out.contains(&msg) {
            out.push(msg);
        }
    }
    if out.is_empty() {
        "MCP connection failed".into()
    } else {
        out.join(" | ")
    }
}
pub enum Liveness {
    Static,
    InteractiveSession,
    ServerJson {
        path: String,
        url_field: String,
        token_field: String,
        pid_field: String,
    },
}
pub fn parse_liveness(v: &Value) -> Result<Liveness, &'static str> {
    let map = v.as_object().ok_or("invalid liveness configuration")?;
    match v["kind"].as_str() {
        Some("static") if map.len() == 1 => return Ok(Liveness::Static),
        Some("interactive_session") if map.len() == 1 => return Ok(Liveness::InteractiveSession),
        Some("server_json")
            if map
                .keys()
                .all(|k| matches!(k.as_str(), "kind" | "path" | "fields")) => {}
        _ => return Err("unsupported liveness configuration"),
    }
    let path = v["path"].as_str().unwrap_or("").trim();
    if !(Path::new(path).is_absolute()
        || path.starts_with("~/")
        || path.starts_with('$')
        || path.starts_with('%'))
        || path.contains("://")
        || path.split(['\\', '/']).any(|s| s == "..")
        || path.chars().any(char::is_control)
    {
        return Err("invalid liveness path");
    }
    let fields = &v["fields"];
    if !fields.is_null()
        && !fields.as_object().is_some_and(|o| {
            o.keys()
                .all(|k| matches!(k.as_str(), "url" | "token" | "pid"))
        })
    {
        return Err("invalid liveness fields");
    }
    let field = |key: &str, default: &str| -> Result<String, &'static str> {
        let s = fields
            .get(key)
            .map_or(Some(default), Value::as_str)
            .ok_or("invalid liveness field")?
            .trim();
        if s.is_empty()
            || !s
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
        {
            return Err("invalid liveness field");
        }
        Ok(s.into())
    };
    Ok(Liveness::ServerJson {
        path: path.into(),
        url_field: field("url", "http")?,
        token_field: field("token", "token")?,
        pid_field: field("pid", "pid")?,
    })
}

crate::hermes_cli::config::readers! {
    Config {
        client_cert,
        client_key,
        identity_header,
    }
}

crate::native::failure::named! {
    NodeAbiMismatchError: ["RuntimeError", "Exception"],
    InvalidMcpUrlError: ["ValueError", "Exception"],
    NonMcpEndpointError: ["ConnectionError", "OSError", "Exception"],
}

pub fn matches_tracked_rpc_methods(value: &str) -> bool {
    matches!(
        value,
        "ping"
            | "tools/call"
            | "resources/list"
            | "resources/read"
            | "prompts/list"
            | "prompts/get"
    )
}

pub fn lookup_availability_problems(key: &str) -> Option<&'static str> {
    match key {
        "missing_app" | "unsupported_os" => Some("missing_app"),
        "unsupported_gpu" => Some("unsupported_gpu"),
        "version_too_old" => Some("version_too_old"),
        _ => None,
    }
}

crate::native::patterns::compiled!(MODULE_PATH_PATTERN, r#"'([^'\n]+?\.node)'|(\S+?\.node):"#);

crate::native::patterns::compiled!(
    ABI_VERSIONS_PATTERN,
    r#"(?s)using\s+NODE_MODULE_VERSION (\d+)\..*?requires\s+NODE_MODULE_VERSION (\d+)"#
);

crate::native::inputs::fields! {
    Body {
        id,
        method,
    }
}

pub const HTTP_REJECTION_BODY_CHARS: usize = 300;
pub const EXC_TRAVERSAL_MAX_NODES: usize = 10_000;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Raw {
        fields,
        kind,
        name,
        path,
        value,
        value_from || "static",
    }
}

crate::native::inputs::required! {
    Fields {
        pid,
        url,
    }
    Rejection {
        body,
        method,
        url,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        client_cert,
        client_key,
    }
    Rejection {
        status,
    }
}

crate::native::inputs::normalized! {
    Raw {
        value_from_strip_lower ["value_from"] trim_lower false true => "static",
    }
}
