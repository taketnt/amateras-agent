//! Explicit, direct loopback metadata requests. No DNS, proxy, redirect or automatic credential lookup.
use serde_json::Value;
use std::{
    cell::RefCell,
    io::{self, Read, Write},
    net::{SocketAddr, TcpStream},
    time::{Duration, Instant},
};
pub const TOTAL_DEADLINE_S: u64 = 15;
const MAX_BODY: usize = 16 * 1024 * 1024;
thread_local! {static OFFLINE:RefCell<Vec<Option<Value>>>=const{RefCell::new(Vec::new())};}
pub fn offline<T>(config: Option<Value>, run: impl FnOnce() -> T) -> T {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            OFFLINE.with(|v| {
                v.borrow_mut().pop();
            });
        }
    }
    OFFLINE.with(|v| v.borrow_mut().push(config));
    let _restore = Reset;
    run()
}
pub fn is_offline() -> bool {
    OFFLINE.with(|v| !v.borrow().is_empty())
}
pub fn offline_config() -> Option<Value> {
    OFFLINE.with(|v| v.borrow().last().cloned().flatten())
}
pub fn offline_skip<T>(run: impl FnOnce() -> T, skipped: impl FnOnce() -> T) -> T {
    if is_offline() {
        skipped()
    } else {
        run()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalEndpoint {
    addr: SocketAddr,
    path: String,
}
fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "invalid local metadata request or response",
    )
}
impl LocalEndpoint {
    pub fn parse(url: &str) -> io::Result<Self> {
        let rest = url.strip_prefix("http://").ok_or_else(invalid)?;
        if !rest.bytes().all(|b| b.is_ascii_graphic()) || rest.contains(['#', '\\', '@', '?', '%'])
        {
            return Err(invalid());
        }
        let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
        let (ip, port) = if let Some(h) = host.strip_prefix("[::1]") {
            (
                "::1",
                if h.is_empty() {
                    "80"
                } else {
                    h.strip_prefix(':').ok_or_else(invalid)?
                },
            )
        } else {
            host.split_once(':').unwrap_or((host, "80"))
        };
        let ip = match ip {
            "localhost" | "127.0.0.1" => std::net::IpAddr::from([127, 0, 0, 1]),
            "::1" => std::net::IpAddr::V6(std::net::Ipv6Addr::LOCALHOST),
            _ => return Err(invalid()),
        };
        let port = port
            .parse::<u16>()
            .ok()
            .filter(|p| *p != 0)
            .ok_or_else(invalid)?;
        if path.split('/').any(|part| matches!(part, "." | "..")) {
            return Err(invalid());
        }
        let path = path.trim_end_matches('/');
        let path = path.strip_suffix("/v1").unwrap_or(path);
        let path = if path == "v1" { "" } else { path };
        Ok(Self {
            addr: SocketAddr::new(ip, port),
            path: if path.is_empty() {
                String::new()
            } else {
                format!("/{path}")
            },
        })
    }
    pub fn normalized(&self) -> String {
        format!("http://{}{}", self.addr, self.path)
    }
}

#[derive(Debug)]
pub struct Response {
    pub status: u16,
    pub body: Value,
}
fn remaining(end: Instant) -> io::Result<Duration> {
    end.checked_duration_since(Instant::now())
        .filter(|v| !v.is_zero())
        .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "local metadata deadline exceeded"))
}
fn chunks(mut raw: &[u8]) -> io::Result<Option<Vec<u8>>> {
    let mut out = Vec::new();
    loop {
        let Some(at) = raw.windows(2).position(|s| s == b"\r\n") else {
            return Ok(None);
        };
        let hex = std::str::from_utf8(&raw[..at])
            .map_err(|_| invalid())?
            .split(';')
            .next()
            .ok_or_else(invalid)?;
        let n = usize::from_str_radix(hex.trim(), 16).map_err(|_| invalid())?;
        if n > MAX_BODY {
            return Err(invalid());
        }
        raw = &raw[at + 2..];
        if n == 0 {
            return Ok(Some(out));
        }
        if raw.len() < n + 2 {
            return Ok(None);
        }
        if &raw[n..n + 2] != b"\r\n" {
            return Err(invalid());
        }
        out.extend_from_slice(&raw[..n]);
        raw = &raw[n + 2..];
    }
}
pub fn get(endpoint: &LocalEndpoint, path: &str, timeout: Duration) -> io::Result<Response> {
    if is_offline() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "offline metadata scope",
        ));
    }
    let resource = path.split('?').next().unwrap_or_default();
    if !matches!(resource, "/v1/props" | "/props" | "/models" | "/v1/models")
        || !path.bytes().all(|b| b.is_ascii_graphic())
        || path.contains(['#', '\\'])
    {
        return Err(invalid());
    }
    let end = Instant::now() + timeout.min(Duration::from_secs(TOTAL_DEADLINE_S));
    let mut socket = TcpStream::connect_timeout(&endpoint.addr, remaining(end)?)?;
    let request = format!(
        "GET {}{} HTTP/1.1\r\nHost: {}\r\nAccept: application/json\r\nConnection: close\r\n\r\n",
        endpoint.path, path, endpoint.addr
    );
    let mut bytes = request.as_bytes();
    while !bytes.is_empty() {
        socket.set_write_timeout(Some(remaining(end)?))?;
        let n = socket.write(bytes)?;
        if n == 0 {
            return Err(invalid());
        }
        bytes = &bytes[n..];
    }
    let mut raw = vec![];
    let mut buf = [0u8; 8192];
    let mut head = None;
    loop {
        socket.set_read_timeout(Some(remaining(end)?))?;
        let n = socket.read(&mut buf)?;
        raw.extend_from_slice(&buf[..n]);
        if raw.len() > MAX_BODY {
            return Err(invalid());
        }
        if head.is_none() {
            let Some(i) = raw.windows(4).position(|w| w == b"\r\n\r\n") else {
                if n == 0 || raw.len() > 65536 {
                    return Err(invalid());
                }
                continue;
            };
            let mut lines = std::str::from_utf8(&raw[..i])
                .map_err(|_| invalid())?
                .split("\r\n");
            let status = lines
                .next()
                .and_then(|s| s.split_whitespace().nth(1))
                .and_then(|s| s.parse::<u16>().ok())
                .ok_or_else(invalid)?;
            if !(200..300).contains(&status) {
                return Ok(Response {
                    status,
                    body: Value::Null,
                });
            }
            let mut length = None;
            let mut chunked = false;
            for line in lines {
                let (key, value) = line.split_once(':').ok_or_else(invalid)?;
                if key.eq_ignore_ascii_case("content-length") {
                    length = Some(value.trim().parse::<usize>().map_err(|_| invalid())?);
                }
                if key.eq_ignore_ascii_case("transfer-encoding") {
                    chunked = value.trim().eq_ignore_ascii_case("chunked");
                    if !chunked {
                        return Err(invalid());
                    }
                }
            }
            if chunked && length.is_some() {
                return Err(invalid());
            }
            head = Some((i + 4, status, length, chunked));
        }
        let (start, status, length, chunked) = head.ok_or_else(invalid)?;
        let data = &raw[start..];
        let decoded;
        let complete = if chunked {
            if !data.ends_with(b"\r\n\r\n") && n != 0 {
                continue;
            }
            match chunks(data)? {
                Some(v) => {
                    decoded = v;
                    decoded.as_slice()
                }
                None if n > 0 => continue,
                None => return Err(invalid()),
            }
        } else if let Some(size) = length {
            if size > MAX_BODY {
                return Err(invalid());
            }
            if data.len() < size {
                if n == 0 {
                    return Err(invalid());
                }
                continue;
            }
            &data[..size]
        } else if n != 0 {
            continue;
        } else {
            data
        };
        return Ok(Response {
            status,
            body: serde_json::from_slice(complete).unwrap_or_default(),
        });
    }
}
pub fn stream<T>(
    endpoint: &LocalEndpoint,
    path: &str,
    timeout: Duration,
    consume: impl FnOnce(&Response) -> T,
) -> io::Result<T> {
    get(endpoint, path, timeout).map(|r| consume(&r))
}

crate::hermes_cli::config::readers! {
    Settings {
        ssl_ca_cert,
        ssl_verify,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Settings {
        ssl_ca_cert,
        ssl_verify,
    }
}
