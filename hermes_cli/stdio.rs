//! UTF-8 child environment and loss-tolerant final output. Process-global
//! console changes are delegated to the host that owns the terminal.
use std::{
    collections::BTreeMap,
    io::{self, Write},
};

pub const DISABLE_WINDOWS_UTF8: &str = "AMATERAS_DISABLE_WINDOWS_UTF8";

pub const fn is_windows() -> bool {
    cfg!(target_os = "windows")
}

pub fn tolerate_lost_stdout<W: Write>(
    stdout: &mut Option<W>,
    print_last_lines: impl FnOnce(&mut W) -> io::Result<()>,
) -> io::Result<()> {
    let Some(out) = stdout.as_mut() else {
        return Ok(());
    };
    if let Err(error) = print_last_lines(out).and_then(|_| out.flush()) {
        let lost = error.kind() == io::ErrorKind::BrokenPipe
            || (cfg!(unix) && matches!(error.raw_os_error(), Some(5 | 32)));
        if !lost {
            return Err(error);
        }
        // A closed stream is no longer available for subsequent shutdown writes.
        *stdout = None;
    }
    Ok(())
}

pub trait WindowsHost {
    fn notepad_available(&self) -> bool;
    fn is_tool_directory(&self, path: &str) -> bool;
    fn set_console_code_pages(&mut self, code_page: u32) -> io::Result<()>;
    fn configure_utf8_replace(&mut self, stream: &str) -> io::Result<()>;
}

#[derive(Default)]
pub struct StdioConfig {
    configured: bool,
}

impl StdioConfig {
    pub fn configure_windows_stdio(
        &mut self,
        env: &mut BTreeMap<String, String>,
        host: &mut impl WindowsHost,
    ) -> bool {
        self.configure(is_windows(), env, host)
    }

    fn configure(
        &mut self,
        windows: bool,
        env: &mut BTreeMap<String, String>,
        host: &mut impl WindowsHost,
    ) -> bool {
        if std::mem::replace(&mut self.configured, true)
            || !windows
            || matches!(
                env.get(DISABLE_WINDOWS_UTF8).map(String::as_str),
                Some("1" | "true" | "True" | "yes")
            )
        {
            return false;
        }
        env.entry("PYTHONIOENCODING".into())
            .or_insert_with(|| "utf-8".into());
        env.entry("PYTHONUTF8".into()).or_insert_with(|| "1".into());
        if ["EDITOR", "VISUAL"]
            .iter()
            .all(|key| env.get(*key).is_none_or(String::is_empty))
            && host.notepad_available()
        {
            env.insert("EDITOR".into(), "notepad".into());
        }
        if let Some(root) = env
            .get("LOCALAPPDATA")
            .filter(|v| !v.is_empty() && !v.contains(';'))
        {
            let old = env.get("PATH").cloned().unwrap_or_default();
            let mut prefix = Vec::new();
            for suffix in [
                r"amateras\git\cmd",
                r"amateras\git\bin",
                r"amateras\git\usr\bin",
                r"amateras\amateras-agent\venv\Scripts",
                r"Microsoft\WinGet\Links",
            ] {
                let path = format!("{}\\{suffix}", root.trim_end_matches(['/', '\\']));
                if !old.split(';').any(|v| v.eq_ignore_ascii_case(&path))
                    && host.is_tool_directory(&path)
                {
                    prefix.push(path);
                }
            }
            if !prefix.is_empty() {
                if !old.is_empty() {
                    prefix.push(old);
                }
                env.insert("PATH".into(), prefix.join(";"));
            }
        }
        let _ = host.set_console_code_pages(65001);
        for stream in ["stdout", "stderr", "stdin"] {
            let _ = host.configure_utf8_replace(stream);
        }
        true
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("AMATERAS_DISABLE_WINDOWS_UTF8", InputType::Text, None),
        Input::new("EDITOR", InputType::Text, None),
        Input::new("LOCALAPPDATA", InputType::Text, None),
        Input::new("PATH", InputType::Text, None),
        Input::new("VISUAL", InputType::Text, None),
    ]
};

#[cfg(test)]
mod tests {
    use super::*;

    struct Host;
    impl WindowsHost for Host {
        fn notepad_available(&self) -> bool {
            true
        }
        fn is_tool_directory(&self, path: &str) -> bool {
            path.ends_with("cmd") || path.ends_with("Links")
        }
        fn set_console_code_pages(&mut self, page: u32) -> io::Result<()> {
            assert_eq!(page, 65001);
            Err(io::ErrorKind::Unsupported.into())
        }
        fn configure_utf8_replace(&mut self, _: &str) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn windows_configuration_is_idempotent_and_preserves_overrides() {
        let mut env = BTreeMap::from([
            ("PYTHONUTF8".into(), "0".into()),
            ("LOCALAPPDATA".into(), r"C:\Tools".into()),
            ("PATH".into(), r"c:\tools\Amateras\Git\CMD".into()),
        ]);
        let mut config = StdioConfig::default();
        assert!(config.configure(true, &mut env, &mut Host));
        assert!(!config.configure(true, &mut env, &mut Host));
        assert_eq!(env["PYTHONUTF8"], "0");
        assert_eq!(env["PATH"].split(';').count(), 2);
        assert_eq!(env["EDITOR"], "notepad");
    }

    #[test]
    fn suppress_only_lost_output() {
        let mut writer = Some(Vec::<u8>::new());
        assert!(tolerate_lost_stdout(&mut writer, |_| Err(io::ErrorKind::Other.into())).is_err());
        tolerate_lost_stdout(&mut writer, |_| Err(io::ErrorKind::BrokenPipe.into())).unwrap();
        assert!(writer.is_none());
        tolerate_lost_stdout(&mut writer, |_| panic!()).unwrap();
    }
}
