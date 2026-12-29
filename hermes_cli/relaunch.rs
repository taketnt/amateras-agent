//! Build an argv for an explicitly approved native relaunch.
use super::_launchers::{installation_command, Launch};
use std::{ffi::OsString, path::Path};

const VALUED: &[&str] = &[
    "-p",
    "--profile",
    "-m",
    "--model",
    "--provider",
    "--reasoning",
    "-s",
    "--skills",
];
const SWITCHES: &[&str] = &["--pass-session-id", "--checkpoints", "--safe-mode", "--cli"];

/// A fresh invocation must explicitly approve any privilege-changing option.
pub fn extract_inherited_flags(argv: &[&str]) -> Vec<OsString> {
    let mut out = Vec::new();
    let mut rest = argv.iter().copied().peekable();
    while let Some(arg) = rest.next() {
        if arg == "--" {
            break;
        }
        if let Some((name, value)) = arg.split_once('=') {
            if VALUED.contains(&name) && !value.is_empty() {
                out.push(arg.into());
            }
        } else if SWITCHES.contains(&arg) {
            out.push(arg.into());
        } else if VALUED.contains(&arg) {
            if let Some(value) = rest.next_if(|s| !s.starts_with('-') && !s.is_empty()) {
                out.push(arg.into());
                out.push(value.into());
            }
        } else if matches!(
            arg,
            "--oneshot"
                | "-z"
                | "--query"
                | "-q"
                | "-t"
                | "--toolsets"
                | "-r"
                | "--resume"
                | "--usage-file"
                | "--in"
        ) {
            rest.next();
        }
    }
    out
}

pub fn build_relaunch_argv(
    root: &Path,
    home: Option<&Path>,
    original: &[&str],
    extra: &[OsString],
    preserve: bool,
) -> Result<Launch, &'static str> {
    let mut args = if preserve {
        extract_inherited_flags(original)
    } else {
        vec![]
    };
    args.extend_from_slice(extra);
    installation_command(root, &args, home)
}

pub trait RelaunchHost {
    fn authorize(&self, launch: &Launch) -> bool;
    fn restore_terminal(&mut self) -> Result<(), String>;
    /// Revalidate executable identity at dispatch. Use direct argv without a shell.
    fn dispatch(&mut self, launch: &Launch) -> Result<i32, String>;
}

pub fn relaunch(launch: &Launch, host: &mut impl RelaunchHost) -> Result<i32, String> {
    launch.revalidate()?;
    if !host.authorize(launch) {
        return Err("relaunch not approved".into());
    }
    host.restore_terminal()?;
    launch.revalidate()?;
    host.dispatch(launch)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inherit_only_session_options() {
        let out = extract_inherited_flags(&[
            "-p",
            "team",
            "--provider=custom",
            "--yolo",
            "--accept-hooks",
            "--",
            "--model",
            "later",
        ]);
        assert_eq!(
            out,
            vec![
                OsString::from("-p"),
                "team".into(),
                "--provider=custom".into()
            ]
        );
        assert!(extract_inherited_flags(&["--provider", "--query", "--cli"]).is_empty());
    }
}
