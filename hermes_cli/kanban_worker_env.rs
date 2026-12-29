//! Only host plumbing and non-secret deployment settings cross a profile boundary.
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};
const HOST_NAMES: &[&str] = &[
    "PATH",
    "HOME",
    "USER",
    "LOGNAME",
    "SHELL",
    "TERM",
    "TZ",
    "LANG",
    "LANGUAGE",
    "TMPDIR",
    "TMP",
    "TEMP",
    "PYTHONPATH",
    "PYTHONUTF8",
    "PYTHONIOENCODING",
    "VIRTUAL_ENV",
    "CONDA_PREFIX",
    "DBUS_SESSION_BUS_ADDRESS",
    "SUDO_USER",
    "DISPLAY",
    "WAYLAND_DISPLAY",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "REQUESTS_CA_BUNDLE",
    "CURL_CA_BUNDLE",
    "NODE_EXTRA_CA_CERTS",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "NO_PROXY",
    "SYSTEMROOT",
    "SYSTEMDRIVE",
    "WINDIR",
    "COMSPEC",
    "PATHEXT",
    "OS",
    "PROCESSOR_ARCHITECTURE",
    "NUMBER_OF_PROCESSORS",
    "PUBLIC",
    "ALLUSERSPROFILE",
    "PROGRAMDATA",
    "PROGRAMFILES",
    "PROGRAMFILES(X86)",
    "PROGRAMW6432",
    "APPDATA",
    "LOCALAPPDATA",
    "USERPROFILE",
    "USERDOMAIN",
    "USERNAME",
    "HOMEDRIVE",
    "HOMEPATH",
    "COMPUTERNAME",
    "PROCESSOR_ARCHITEW6432",
    "AMATERAS_HOME",
    "AMATERAS_REAL_HOME",
    "AMATERAS_SCRATCH_DIR",
    "AMATERAS_RUNTIME_DIR",
    "AMATERAS_INSTALL_ROOT",
    "AMATERAS_PYTHON_SRC_ROOT",
    "AMATERAS_DATA_DIR_SUFFIX",
    "AMATERAS_HOME_MODE",
    "AMATERAS_MANAGED",
    "AMATERAS_CONTAINER",
    "AMATERAS_SKIP_CHMOD",
    "AMATERAS_GATEWAY_LOCK_DIR",
    "AMATERAS_DISABLE_LAZY_INSTALLS",
    "AMATERAS_INSTALL_STATE_DIR",
    "AMATERAS_KANBAN_HOME",
    "AMATERAS_KANBAN_BUSY_TIMEOUT_MS",
    "AMATERAS_MANAGED_DIR",
    "XDG_RUNTIME_DIR",
    "XDG_STATE_HOME",
    "XDG_CONFIG_HOME",
    "XDG_CONFIG_DIRS",
    "XDG_DATA_HOME",
    "XDG_DATA_DIRS",
    "XDG_CACHE_HOME",
    "PREFIX",
    "TERMUX_VERSION",
];
pub type WorkerEnv = BTreeMap<String, String>;
/// Supply names from the launch profile and its source overlays, including keys it overrides.
pub trait WorkerEnvPolicy {
    fn launch_residue(&self, assignee_home: &Path) -> Result<BTreeSet<String>, String>;
    fn deployment_names(&self) -> BTreeSet<String>;
}
pub fn worker_client_env(
    env: &WorkerEnv,
    assignee_home: &Path,
    policy: &impl WorkerEnvPolicy,
) -> Result<WorkerEnv, String> {
    let residue: BTreeSet<_> = policy
        .launch_residue(assignee_home)?
        .into_iter()
        .map(|k| k.to_ascii_uppercase())
        .collect();
    let deployment: BTreeSet<_> = policy
        .deployment_names()
        .into_iter()
        .map(|k| k.to_ascii_uppercase())
        .collect();
    let mut out = WorkerEnv::new();
    for (k, v) in env {
        let key = k.to_ascii_uppercase();
        let deployment = deployment.contains(&key);
        if !deployment && residue.contains(&key) {
            continue;
        }
        if !deployment && !HOST_NAMES.contains(&key.as_str()) && !key.starts_with("LC_") {
            continue;
        }
        if key.is_empty()
            || k.contains(['=', '\0'])
            || v.contains('\0')
            || key.starts_with("HERMES_")
            || [
                "TOKEN",
                "PASSWORD",
                "PASSWD",
                "SECRET",
                "CREDENTIAL",
                "API_KEY",
                "ACCESS_KEY",
                "SSH_AUTH_SOCK",
                "XAUTHORITY",
            ]
            .iter()
            .any(|marker| key.contains(*marker))
        {
            continue;
        }
        if (key.ends_with("_PROXY") || deployment)
            && (v.contains('@') || v.contains('?') || v.contains('#'))
        {
            continue;
        }
        out.insert(k.clone(), v.clone());
    }
    Ok(out)
}
#[cfg(test)]
mod tests {
    use super::*;
    struct Policy;
    impl WorkerEnvPolicy for Policy {
        fn launch_residue(&self, _: &Path) -> Result<BTreeSet<String>, String> {
            Ok(BTreeSet::from(["https_proxy".into(), "plane".into()]))
        }
        fn deployment_names(&self) -> BTreeSet<String> {
            BTreeSet::from(["PLANE".into(), "PLANE_TOKEN".into()])
        }
    }
    #[test]
    fn deny_arbitrary_secrets_and_profile_residue() {
        let env: WorkerEnv = [
            "Path",
            "XDG_ACTIVATION_TOKEN",
            "LC_TIME",
            "unknown",
            "HTTPS_PROXY",
            "PLANE",
            "PLANE_TOKEN",
            "AMATERAS_GATEWAY_LOCK_DIR",
        ]
        .into_iter()
        .map(|k| (k.into(), "v".into()))
        .collect();
        let out = worker_client_env(&env, Path::new("p"), &Policy).unwrap();
        assert_eq!(out.len(), 4);
        assert!(out.contains_key("PLANE"));
        assert!(out.contains_key("Path"));
    }
}
