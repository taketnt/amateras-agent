//! Cross-process marker ownership. The host supplies authorized exclusive OS locks.
pub use super::update_handoff::HANDOFF_PID_ENV;
use crate::utils::files::{atomic_write, WriteOptions};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    time::Duration,
};

pub const UPDATE_MARKER_MAX_AGE_SECONDS: u64 = 1200;
pub const CREATE_TIME_TOLERANCE_SECONDS: f64 = 2.0;
pub const EMPTY_MARKER_GRACE_SECONDS: u64 = 5;
pub const MARKER_NAME: &str = ".amateras-update-in-progress";
pub const CHECKOUT_LOCK_NAME: &str = ".amateras-update.lock";
pub const GIT_CHECKOUT_LOCK_NAME: &str = "amateras-update.lock";
pub const UPDATE_EXIT_CONCURRENT: i32 = 2;

pub fn checkout_lock_path(root: &Path) -> io::Result<PathBuf> {
    let dot = root.join(".git");
    let mut git = if dot.is_dir() {
        dot
    } else if dot.try_exists()? {
        let raw = fs::read_to_string(dot)?;
        let target = raw
            .trim_start_matches('\u{feff}')
            .trim()
            .strip_prefix("gitdir:")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or(io::ErrorKind::InvalidData)?;
        root.join(target)
    } else {
        return Ok(root.join(CHECKOUT_LOCK_NAME));
    };
    let common = git.join("commondir");
    if common.try_exists()? {
        let path = fs::read_to_string(common)?;
        git = git.join(path.trim_start_matches('\u{feff}').trim());
    }
    Ok(git.canonicalize()?.join(GIT_CHECKOUT_LOCK_NAME))
}

pub trait LockHost {
    type Guard;
    /// Reject locations outside authorized roots, links, and unverified handles.
    fn exclusive(&self, path: &Path, timeout: Duration) -> io::Result<Self::Guard>;
    fn current(&self) -> Identity;
    fn now(&self) -> u64;
    /// None means gone. Some(None) means live with unknown start time.
    fn observe(&self, pid: u32) -> Option<Option<f64>>;
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Identity {
    pub pid: u32,
    pub ct: Option<f64>,
}

pub fn incarnation_live(
    id: Identity,
    current: Identity,
    observed: Option<Option<f64>>,
) -> Option<bool> {
    if id.pid == 0 {
        return Some(false);
    }
    if id.pid == current.pid {
        return Some(match (id.ct, current.ct) {
            (None, None) => true,
            (Some(t), Some(now)) => {
                (now - t).abs() <= 0.005 || t.fract() == 0.0 && (0.0..1.0).contains(&(now - t))
            }
            _ => false,
        });
    }
    let Some(actual) = observed else {
        return Some(false);
    };
    Some((actual? - id.ct?).abs() <= CREATE_TIME_TOLERANCE_SECONDS)
}

#[derive(Clone, Debug)]
pub struct Marker {
    pub owner: Identity,
    pub started: u64,
    pub delegate: Option<Identity>,
    pub runs: Vec<String>,
}

fn run_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

fn time(s: &str) -> Option<f64> {
    let v = s.strip_prefix("ct:")?;
    if !v.bytes().all(|b| b.is_ascii_digit() || b == b'.') || v.starts_with('.') || v.ends_with('.')
    {
        return None;
    }
    v.parse::<f64>().ok().filter(|t| t.is_finite())
}

pub fn parse_marker(raw: &[u8]) -> Option<Marker> {
    let text = String::from_utf8_lossy(raw);
    let mut lines = text
        .trim_start_matches('\u{feff}')
        .split('\n')
        .map(str::trim);
    let pid = lines.next()?.parse::<u32>().ok()?;
    let started = lines.next()?.parse::<u64>().ok()?;
    let ct = time(lines.next().unwrap_or_default());
    let mut m = Marker {
        owner: Identity { pid, ct },
        started,
        delegate: None,
        runs: Vec::new(),
    };
    for line in lines {
        if let Some(id) = line.strip_prefix("run:").filter(|s| run_id(s)) {
            m.runs.push(id.to_owned());
        }
        if m.delegate.is_none() {
            if let Some((p, t)) = line
                .strip_prefix("delegate:")
                .and_then(|s| s.split_once(' '))
            {
                if let (Ok(pid), Some(ct)) = (p.parse(), time(t)) {
                    m.delegate = Some(Identity { pid, ct: Some(ct) });
                }
            }
        }
    }
    Some(m)
}

impl Marker {
    fn live(&self, id: Identity, host: &impl LockHost) -> bool {
        incarnation_live(id, host.current(), host.observe(id.pid)).unwrap_or_else(|| {
            host.now().saturating_sub(self.started) <= UPDATE_MARKER_MAX_AGE_SECONDS
        })
    }

    pub fn live_pid(&self, host: &impl LockHost) -> Option<u32> {
        std::iter::once(self.owner)
            .chain(self.delegate)
            .find(|id| self.live(*id, host))
            .map(|id| id.pid)
    }

    pub fn canonical(&self, owner: Identity) -> Vec<u8> {
        let ct = owner.ct.map(|t| format!("ct:{t:.3}")).unwrap_or_default();
        let mut body = format!("{}\n{}\n{ct}\n", owner.pid, self.started);
        for run in &self.runs {
            body.push_str(&format!("run:{run}\n"));
        }
        body.into_bytes()
    }
}

pub fn judge_marker(
    raw: &[u8],
    host: &impl LockHost,
) -> (&'static str, Option<u32>, Option<String>) {
    let Some(m) = parse_marker(raw) else {
        return ("malformed", None, None);
    };
    let live = m.live_pid(host);
    let ours = std::iter::once(m.owner)
        .chain(m.delegate)
        .any(|id| id.pid == host.current().pid && m.live(id, host));
    (
        if ours {
            "ours"
        } else if live.is_some() {
            "live"
        } else {
            "dead"
        },
        live,
        m.runs.first().cloned(),
    )
}

fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if path.is_symlink() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    atomic_write(
        path,
        &WriteOptions {
            mode: Some(0o600),
            create_mode: Some(0o600),
            ..Default::default()
        },
        |f| f.write_all(bytes),
    )
}

pub struct UpdateLock<'a, H: LockHost> {
    host: &'a H,
    _checkout: H::Guard,
    path: PathBuf,
    body: Vec<u8>,
    held: bool,
}

impl<'a, H: LockHost> UpdateLock<'a, H> {
    pub fn acquire(host: &'a H, home: &Path, install: &Path, run: &str) -> io::Result<Self> {
        let owner = host.current();
        if owner.pid == 0 || !run_id(run) || owner.ct.is_some_and(|t| !t.is_finite() || t < 0.0) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let checkout = host.exclusive(&checkout_lock_path(install)?, Duration::from_secs(3))?;
        let path = home.join(MARKER_NAME);
        let _mutex = host.exclusive(&path.with_extension("lock"), Duration::from_secs(10))?;
        if path.is_symlink() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        if path.try_exists()? && judge_marker(&fs::read(&path)?, host).0 != "dead" {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let m = Marker {
            owner,
            started: host.now(),
            delegate: None,
            runs: vec![run.to_owned()],
        };
        let body = m.canonical(owner);
        write(&path, &body)?;
        Ok(Self {
            host,
            _checkout: checkout,
            path,
            body,
            held: true,
        })
    }

    pub fn release(&mut self) -> io::Result<()> {
        if !self.held {
            return Ok(());
        }
        let _mutex = self
            .host
            .exclusive(&self.path.with_extension("lock"), Duration::from_secs(10))?;
        if self.path.is_symlink() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let raw = fs::read(&self.path)?;
        let m = parse_marker(&raw).ok_or(io::ErrorKind::InvalidData)?;
        if !raw.starts_with(&self.body)
            || m.owner.pid != self.host.current().pid
            || !m.live(m.owner, self.host)
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        if let Some(d) = m
            .delegate
            .filter(|id| id.pid != m.owner.pid && m.live(*id, self.host))
        {
            write(&self.path, &m.canonical(d))?;
        } else {
            fs::remove_file(&self.path)?;
        }
        self.held = false;
        Ok(())
    }
}

impl<H: LockHost> Drop for UpdateLock<'_, H> {
    fn drop(&mut self) {
        let _ = self.release();
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("AMATERAS_HOME", InputType::Text, None),
        Input::new("PATH", InputType::Text, None),
    ]
};

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct UpdateHolder {
        pid: i64,
        age_seconds: f64,
        reason: Option<String> => null,
        held: bool => false,
    }
}

crate::native::failure::named! {
    MarkerBusy: ["OSError", "Exception"],
}

pub const WHOLE_SECOND_CT: f64 = 1.0;
pub const MAX_ANCESTRY_DEPTH: usize = 128;
pub const WINDOWS_LOCK_OFFSET: usize = 1 << 20;
pub const OWN_PID_TMP_STALE_SECONDS: f64 = 60.0;
pub const MUTEX_WAIT_SECONDS: f64 = 10.0;
pub const CHECKOUT_CONTENTION_WAIT_SECONDS: f64 = 3.0;

crate::native::inputs::required! {
    Held {
        fd,
        lease,
        owned,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Held {
        lease,
    }
}

crate::native::inputs::checks! {
    Held {
        has_lease ["lease"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_pid_reuse_and_legacy_precision() {
        let me = Identity {
            pid: 4,
            ct: Some(8.3),
        };
        assert_eq!(
            incarnation_live(
                Identity {
                    pid: 4,
                    ct: Some(8.0)
                },
                me,
                None
            ),
            Some(true)
        );
        assert_eq!(
            incarnation_live(
                Identity {
                    pid: 5,
                    ct: Some(8.0)
                },
                me,
                Some(Some(12.0))
            ),
            Some(false)
        );
        let m = parse_marker(b"4\r\n42\r\nct:8.3\r\ndelegate:5 ct:12.1\nrun:a-1\n").unwrap();
        assert_eq!(m.delegate.unwrap().pid, 5);
        assert_eq!(m.runs, ["a-1"]);
    }
}
