//! The host owns process handles and platform calls. No shell or inherited credentials.
use crate::terminal_backends::environment_session_env::SessionEnv;
use std::{collections::BTreeMap, path::Path};

pub fn server_child_env(base: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    let mut clean = BTreeMap::new();
    for (k, v) in base {
        let upper = k.to_ascii_uppercase();
        if [
            "_API_KEY",
            "_TOKEN",
            "_SECRET",
            "PASSWORD",
            "_CREDENTIALS",
            "_ACCESS_KEY",
        ]
        .iter()
        .any(|m| upper.contains(*m))
        {
            continue;
        }
        let setting = BTreeMap::from([(k.clone(), v.clone())]);
        if SessionEnv::new(&setting).is_ok() {
            clean.extend(setting);
        }
    }
    clean
}
pub struct Launch<'a> {
    pub executable: &'a Path,
    pub args: &'a [String],
    pub env: BTreeMap<String, String>,
    pub owned: bool,
}
pub trait ProcessHost {
    type Process;
    /// The handle must close only once and terminate assigned processes on drop.
    type Job;
    fn approve(&mut self, request: &Launch<'_>) -> bool;
    fn windows(&self) -> bool;
    fn create_kill_on_close_job(&mut self) -> Result<Self::Job, String>;
    /// With owned=true on POSIX, register process identity for purpose llama-server.
    fn spawn(&mut self, request: &Launch<'_>, suspended: bool) -> Result<Self::Process, String>;
    fn assign(&mut self, job: &mut Self::Job, process: &mut Self::Process) -> Result<(), String>;
    fn resume(&mut self, process: &mut Self::Process) -> Result<(), String>;
    fn kill_and_wait(&mut self, process: &mut Self::Process, timeout_seconds: u64);
}
pub fn spawn_server<H: ProcessHost>(
    host: &mut H,
    executable: &Path,
    args: &[String],
    base: &BTreeMap<String, String>,
    owned: bool,
) -> Result<(H::Process, Option<H::Job>), String> {
    let name = executable
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !executable.is_absolute()
        || !matches!(name.as_str(), "llama-server" | "llama-server.exe")
        || args
            .iter()
            .any(|s| s.contains('\0') || s.starts_with("--api-key") || s.starts_with("--hf-token"))
    {
        return Err("Invalid local server launch".into());
    }
    let request = Launch {
        executable,
        args,
        env: server_child_env(base),
        owned,
    };
    if !host.approve(&request) {
        return Err("Local server launch refused".into());
    }
    if !host.windows() {
        return host.spawn(&request, false).map(|p| (p, None));
    }
    let mut job = host.create_kill_on_close_job()?;
    let mut child = host.spawn(&request, true)?;
    if let Err(err) = host
        .assign(&mut job, &mut child)
        .and_then(|_| host.resume(&mut child))
    {
        host.kill_and_wait(&mut child, 10);
        drop(job);
        drop(child);
        return Err(err);
    }
    Ok((child, Some(job)))
}
crate::native::inputs::fields! {
    Kwargs {
        creationflags => 0,
    }
}

crate::native::inputs::assign! {
    Kwargs {
        set_creationflags ["creationflags"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn credentials_are_not_inherited() {
        let base = BTreeMap::from([
            ("LANG".into(), "C".into()),
            ("token".into(), "x".into()),
            ("X_Api_Key".into(), "x".into()),
        ]);
        assert_eq!(
            server_child_env(&base),
            BTreeMap::from([("LANG".into(), "C".into())])
        );
    }
}
