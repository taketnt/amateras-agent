//! Run the caller's executable and arguments directly. The caller controls
//! repository policy, executable selection, argument validation and environment.
use std::{
    collections::BTreeMap,
    io::{self, Read},
    path::Path,
    process::{Command, ExitStatus, Stdio},
    sync::mpsc::{self, Receiver, RecvTimeoutError},
    thread,
    time::{Duration, Instant},
};

#[derive(Debug)]
pub struct CompletedProcess {
    pub args: Vec<String>,
    pub status: ExitStatus,
    pub stdout: String,
    pub stderr: String,
}

fn capture(mut pipe: impl Read + Send + 'static) -> io::Result<Receiver<io::Result<Vec<u8>>>> {
    let (tx, rx) = mpsc::channel();
    thread::Builder::new().spawn(move || {
        let mut bytes = Vec::new();
        let result = pipe.read_to_end(&mut bytes).map(|_| bytes);
        let _ = tx.send(result);
    })?;
    Ok(rx)
}
fn decode(rx: Receiver<io::Result<Vec<u8>>>, remaining: Duration) -> io::Result<String> {
    let bytes = rx.recv_timeout(remaining).map_err(|e| match e {
        RecvTimeoutError::Timeout => io::ErrorKind::TimedOut,
        RecvTimeoutError::Disconnected => io::ErrorKind::BrokenPipe,
    })??;
    Ok(String::from_utf8_lossy(&bytes)
        .replace("\r\n", "\n")
        .replace('\r', "\n"))
}

/// Non-zero exit codes remain ordinary results. An absent executable or
/// working directory returns an I/O error. Timeout returns ErrorKind::TimedOut.
pub fn run_git(
    args: &[&str],
    cwd: Option<&Path>,
    env: Option<&BTreeMap<String, String>>,
    timeout: Duration,
    git: Option<&str>,
) -> io::Result<CompletedProcess> {
    let executable = git.unwrap_or("git");
    let mut command = Command::new(executable);
    if let Some(dir) = cwd {
        command.current_dir(dir);
    }
    if let Some(vars) = env {
        command.env_clear().envs(vars);
    }
    let mut child = command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let start = Instant::now();
    let remaining = || timeout.saturating_sub(start.elapsed());
    let result = (|| {
        let out = capture(child.stdout.take().expect("piped stdout"))?;
        let err = capture(child.stderr.take().expect("piped stderr"))?;
        let stdout = decode(out, remaining())?;
        let stderr = decode(err, remaining())?;
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break status;
            }
            let wait = remaining();
            if wait.is_zero() {
                return Err(io::ErrorKind::TimedOut.into());
            }
            thread::sleep(wait.min(Duration::from_millis(5)));
        };
        Ok(CompletedProcess {
            args: std::iter::once(executable)
                .chain(args.iter().copied())
                .map(str::to_owned)
                .collect(),
            status,
            stdout,
            stderr,
        })
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn missing_executable_is_an_io_error() {
        assert_eq!(
            run_git(
                &[],
                None,
                None,
                Duration::from_secs(1),
                Some("amateras-missing-test-executable")
            )
            .unwrap_err()
            .kind(),
            io::ErrorKind::NotFound
        );
    }
    #[cfg(unix)]
    #[test]
    fn captures_output_and_preserves_nonzero_exit() {
        let vars = BTreeMap::from([("LABEL".into(), "test".into())]);
        let cmd =
            r#"read line && exit 1; printf '%s\r\n\377' "$LABEL"; printf 'note\r' >&2; exit 17"#;
        let result = run_git(
            &["-c", cmd],
            Some(Path::new("/")),
            Some(&vars),
            Duration::from_secs(2),
            Some("/bin/sh"),
        )
        .unwrap();
        assert_eq!(result.stdout, "test\n�");
        assert_eq!(result.stderr, "note\n");
        assert_eq!(result.status.code(), Some(17));
    }
    #[cfg(unix)]
    #[test]
    fn times_out_and_reaps_child() {
        let error = run_git(
            &["2"],
            None,
            None,
            Duration::from_millis(30),
            Some("/bin/sleep"),
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    }
}

#[cfg(test)]
mod tool_path_tests {
    use super::*;
    #[cfg(unix)]
    #[test]
    fn missing_cwd_and_argv() {
        let args = ["-c", "pwd"];
        let run = |cwd: &Path| {
            run_git(
                &args,
                Some(cwd),
                Some(&BTreeMap::new()),
                Duration::from_secs(3),
                Some("/bin/sh"),
            )
        };
        let result = run(Path::new("/")).unwrap();
        assert_eq!(result.args, ["/bin/sh", "-c", "pwd"]);
        assert_eq!(result.stdout, "/\n");
        assert_eq!(
            run(Path::new("/dev/null/missing")).unwrap_err().kind(),
            io::ErrorKind::NotADirectory
        );
    }
}
