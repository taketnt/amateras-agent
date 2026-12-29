//! Explicit, best-effort signing for an installer-owned interpreter only.
use std::path::Path;

pub const IDENTIFIER: &str = "com.taketnt.amateras.managed-python";

#[cfg(any(target_os = "macos", test))]
fn sign(path: &Path, mut run: impl FnMut(&[&str], &Path) -> bool) -> bool {
    if !path.is_absolute() {
        return false;
    }
    let requirement = format!("=designated => identifier \"{IDENTIFIER}\"");
    run(
        &[
            "--force",
            "--deep",
            "--sign",
            "-",
            "--timestamp=none",
            "--identifier",
            IDENTIFIER,
            "--requirements",
            &requirement,
        ],
        path,
    ) && run(&["--verify", "--deep", "--strict"], path)
}

#[cfg(target_os = "macos")]
pub fn sign_managed_python(python: &Path) -> bool {
    sign(python, |args, path| {
        std::process::Command::new("/usr/bin/codesign")
            .args(args)
            .arg(path)
            .output()
            .is_ok_and(|output| output.status.success())
    })
}

#[cfg(not(target_os = "macos"))]
pub fn sign_managed_python(_python: &Path) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verify_is_required_and_only_runs_after_signing() {
        let path = std::env::temp_dir().join("managed python");
        let mut calls = 0;
        assert!(!sign(&path, |args, target| {
            assert_eq!(target, path.as_path());
            calls += 1;
            args.contains(&IDENTIFIER)
        }));
        assert_eq!(calls, 2);
        calls = 0;
        assert!(!sign(&path, |_, _| {
            calls += 1;
            false
        }));
        assert_eq!(calls, 1);
    }
}
